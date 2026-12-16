//! What a program can find out about the project: its files, what is in
//! them, and what git has to say.
//!
//! ```lisp
//! (list-dir path)                 ; ((:name :path :dir)...), directories first
//! (list-dir path true)            ; and what git ignores, too
//! (path-name "/a/b.rs")           ; "b.rs"
//! (path-parent "/a/b.rs")         ; "/a", and nil when there is none
//! (path-join "/a" "b.rs")         ; "/a/b.rs"
//!
//! (file-exists? path)             ; is there anything there
//! (dir? path)                     ; a directory, or a link to one
//! (file-info path)                ; (:name :path :kind :dir :size :modified
//!                                 ;  :mode :links :uid :gid :target), or nil
//! (rename-file from to)           ; nil, or what went wrong
//! (copy-file from to)             ; and all in it: nil, or what went wrong
//! (copy-file from to (fn (problem) ...))  ; the same, in the background
//! (delete-file path)              ; to the trash: nil, or what went wrong
//! (delete-file path true)         ; gone for good
//! (make-dir path)                 ; and the ones above it
//! (make-file path)                ; an empty file, never in another's place
//! (make-link target path)         ; a symbolic link at path, to target
//! (make-link target path true)    ; a hard one
//! (set-file-mode path "755")      ; or 493: the permissions, as chmod
//!
//! (spawn "ls" '("-l") dir (fn (done problem) ...))  ; (:status :out :err)
//!
//! (regex-match "(\\w+)\\.rs$" "a/main.rs")    ; ("main.rs" "main"), or nil
//! (regex-replace "(\\w+)\\.txt" text "$1.md") ; every match replaced
//!
//! (walk-files (fn (files) ...))   ; every file, as a path from the root
//! (fuzzy "mnrs" files 100)        ; the ones a few letters mean, best first
//! (fuzzy "wsave" rows 100 '(:label :detail))  ; rows, by what those are
//! (grep "needle" 500 (fn (places) ...))   ; ((:path :file :line :col :text)...)
//! (workspace-symbols "name" 500 (fn (places) ...))  ; the same, :text the symbol
//! (structural-search "$x$.unwrap()" 'rust 500 (fn (places) ...))
//!                                 ; code of that shape: grep's places and
//!                                 ; :end-line :end-col :match :captures
//! (structural-search "$x$.unwrap()" 'rust 500 "$x$?" (fn (places) ...))
//!                                 ; and each one's :replacement
//! (structural-check "$x$.unwrap(" 'rust)  ; what is wrong with it, or nil
//! (structural-replace "$x$.unwrap()" "$x$?" nil (fn (done) ...))
//!                                 ; (:changes :files :skipped)
//! (structural-replace "$x$.unwrap()" "$x$?" nil places (fn (done) ...))
//!                                 ; only those structural-search gave
//!
//! (git 'status (fn (files problem) ...))
//! (git 'commit "message" (fn (output problem) ...))
//! ```
//!
//! A path that does not start at the top is the project's. `rename-file`,
//! `copy-file` and `make-link` never put one file in the place of another,
//! and the tabs that had a renamed file, or one in the directory, go with
//! it.
//!
//! `file-info` is of what is at the path, a link itself and not what it
//! points to: `:kind` is `'file`, `'dir`, `'link` or `'other`, and `:dir`
//! whether it is a directory or a link to one. `:size` is in bytes,
//! `:modified` in seconds since 1970, `:mode` the permission bits as a
//! number (493 for 755), `:links` how many names the file has, `:uid`
//! and `:gid` its owner and group as numbers, and `:target` where a link
//! points, as it was written. What the system does not tell is nil.
//!
//! `copy-file` copies a directory with all in it, links as links, and
//! keeps when each file was last changed.
//!
//! What takes time is given a function to call when it is done: walking
//! the project, searching it, everything git does, and a program
//! `spawn`ed. A git function is called with the answer and nil, or with
//! nil and what went wrong. `spawn` runs a program with no shell between
//! (`(spawn "sh" (list "-c" line) ...)` for one), in `dir`, nil for the
//! project's, with nothing to read, in the project's environment (see
//! `:workspace.reload_env`; a program spawned while it is being worked out
//! waits for it); its function is called with `(:status :out :err)`, the
//! exit code (nil when a signal stopped it) and what it printed, and nil,
//! or with nil and why it could not be run.
//!
//! What `git` can be asked, each followed by the function to call:
//! - `'status`: the changed files, each `(:path :file :index :worktree
//!   :staged :unstaged :untracked :conflicted :orig)`. `:path` is the
//!   whole path and `:file` the path in the repository; `:index` and
//!   `:worktree` are git's letters for the file.
//! - `'head`: `(:name :detached :upstream :ahead :behind :root :doing
//!   :step :steps)`. `:doing` is what git stopped in the middle of,
//!   `'rebase`, `'merge`, `'cherry-pick` or `'revert`, and `:step` of
//!   `:steps` how far a rebase is; nil when there is nothing of the kind.
//! - `'overview limit`: all of it in one go, `(:head :files :branches
//!   :remotes :tags :commits :stashes)`, with the last `limit` commits.
//! - `'branches`: each `(:name :current :upstream :track :date :subject)`.
//! - `'remotes`: the branches of the remotes as the last fetch left them,
//!   each `(:name :remote :branch :date :subject)`: `:name` is git's for
//!   it here (`"origin/main"`), `:branch` the remote's own (`"main"`).
//! - `'tags`: each `(:name :annotated :date :subject)`.
//! - `'blame path revision`: who last changed each line of a file, as it
//!   is at `revision` (nil for as it is on disk), each `(:hash :short
//!   :author :date :summary :path :previous :previous-path :text)`.
//!   `:hash` is nil for a line no commit has yet, `:path` what the file
//!   was called in that commit, and `:previous` the commit before it, in
//!   which the file was `:previous-path`: nil if it was not there.
//! - `'log revision limit`: the commits from `revision` (nil for where the
//!   repository is), each `(:hash :short :author :date :refs :subject
//!   :parents)`, `:parents` the hashes of its parents.
//! - `'log-graph options`: the commits of every branch, remote branch and
//!   tag, and of HEAD, children before their parents, as `'log` gives
//!   them, each with its row of the graph: `:graph` its text (`●`, `│`,
//!   `─`, `╮` and the like) and `:lanes` which parts of it are in which
//!   lane's color, `((start end lane) ...)` in chars. `options` is a list
//!   of names and values, nil for none: `:branch` (only its commits),
//!   `:author`, `:text` (in the message, as it is written, in any case),
//!   `:path` (only those that change it), `:skip` (how many to leave out
//!   first), `:limit` (how many, 100 if none), `:graph` (false for a `●`
//!   in each row and no lines, as by an author or a text the commits are
//!   mostly not each other's parents).
//! - `'commit-files revision`: `(:message :files)`, the commit's whole
//!   message and the files it changed from its first parent, each
//!   `(:status :path :file :orig)`: git's letter for how, the whole path,
//!   the path in the repository, and what it was before a rename, or nil.
//! - `'commit-diff revision file orig`: what the commit changed in the
//!   file, from its first parent, as a diff; `orig` as `'commit-files`
//!   gives it.
//! - `'conflict-sides file`: `(:base :ours :theirs)`, a file with
//!   conflicts as the common ancestor, our side and theirs have it
//!   (`:1:`, `:2:`, `:3:`), each nil where that side has no such file;
//!   `file` is its path in the repository.
//! - `'stashes`: each `(:index :date :message)`.
//! - `'diff file staged`, `'diff-all`, `'show revision`, `'stash-show
//!   index`, `'message revision` (a commit's whole message): text. `file`
//!   is one of `'status`'s.
//! - `'changes file`: the file's changes from HEAD to disk as one diff,
//!   and which of them are staged: `(:diff :staged :unstaged :lines
//!   :hunks)`. `:staged` and `:unstaged` are what `'diff` gives of each.
//!   `:lines` has each changed line of `:diff`, counted from 0, as `(at
//!   side lines)`: `side` is `'staged` or `'unstaged`, and `lines` the
//!   lines of that diff that `'apply` takes for it. Each of `:hunks` is
//!   `(:from :to :staged :stage :unstage)`: its lines of `:diff`, from its
//!   `@@` line up to but not `:to`; `'yes`, `'no` or `'partly`; and the
//!   lines of `:unstaged` that stage all of it, of `:staged` that unstage
//!   it.
//! - `'stage path`, `'unstage path`, `'stage-all`, `'unstage-all`,
//!   `'discard file`, `'commit message`, `'amend message`, `'extend` (what
//!   is staged into the last commit, its message kept), `'checkout
//!   branch`, `'create-branch name [start]`, `'delete-branch name`,
//!   `'fetch`, `'pull`, `'push`, `'stash`, `'stash-apply index`,
//!   `'stash-pop index`, `'stash-drop index`: what git printed.
//! - `'track name` (go to the local branch that follows a remote's, made
//!   first if there is none), `'delete-remote-branch name` (on the remote
//!   itself), `'create-tag name start message` (`start` nil for where the
//!   repository is; with a `message` that is not nil, a tag with a message
//!   of its own), `'delete-tag name`, `'push-tag name`: what git printed.
//! - `'apply diff from to how`: only the changes on some lines of a diff
//!   that `'diff` gave, the lines counted from 0 through its text, from
//!   `from` up to but not `to`. `how` is `'stage` (of a diff of what is
//!   not staged), `'unstage` (of one of what is) or `'discard` (out of the
//!   file itself, of a diff of what is not staged). A changed line that is
//!   not among them stays as it is.
//! - `'take path side`: a file both sides changed, settled as `'ours` or
//!   `'theirs` has it.
//! - `'cherry-pick revision`, `'revert revision`, `'reset revision keep`
//!   (`'soft`, `'mixed` or `'hard`), `'merge revision`, `'rebase onto`,
//!   `'rebase-interactive from todo` (the commits from `from` on, done
//!   again as the list `todo` says, which is what `git rebase -i` would
//!   open in an editor), and for what git stopped in the middle of,
//!   `'continue`, `'abort` and `'skip`: what git printed.

use crate::buffer_api::field;
use crate::env::{EnvCell, ProjectEnv};
use crate::panel::{is_function, word, wrong};
use crate::script::{self, Script};
use crate::search::{self, Hit};
use crate::{structural, syntax};
use anyhow::Context as _;
use gpui::App;
use med_git::{
    Apply, BlameLine, Branch, ChangedFile, Changes, Commit, FileStatus, Head, LogQuery, Overview,
    RemoteBranch, Repo, Reset, Stash, Tag,
};
use med_lisp::{Arity, Error, ErrorKind, Interp, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// How long a search waits for more to be typed before it starts.
const SEARCH_DELAY: Duration = Duration::from_millis(120);

fn failed(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Raised, message)
}

fn path_value(path: &Path) -> Value {
    Value::from(path.display().to_string())
}

/// A list that goes name, value, name, value.
pub(crate) fn record<const N: usize>(fields: [(&str, Value); N]) -> Value {
    Value::list(
        fields
            .into_iter()
            .flat_map(|(name, value)| [Value::keyword(name), value]),
    )
}

pub(crate) fn text_or_nil(text: Option<&str>) -> Value {
    text.map_or(Value::Nil, Value::from)
}

/// The function a program gave to be called later: the last argument.
fn callback(name: &str, value: &Value) -> Result<Value, Error> {
    match is_function(value) {
        true => Ok(value.clone()),
        false => Err(wrong(name, "a function to call, last", value)),
    }
}

/// How many of something a program asked for.
fn count(name: &str, value: &Value) -> Result<usize, Error> {
    match value {
        Value::Int(count) if *count >= 0 => Ok(*count as usize),
        other => Err(wrong(name, "a count", other)),
    }
}

/// What `fuzzy` looks in of a row: the values after the names `fields`,
/// with a space between them.
fn row_text(row: &Value, fields: &[Value]) -> Result<String, Error> {
    if !matches!(row, Value::Nil | Value::Pair(_)) {
        return Err(wrong("fuzzy", "rows that go name, value", row));
    }
    let mut text = String::new();
    for field in fields {
        let mut items = row.iter();
        while let Some(name) = items.next() {
            let value = items.next();
            if name != field {
                continue;
            }
            if let Some(value) = value.filter(|value| !value.is_nil()) {
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(&value.display());
            }
            break;
        }
    }
    Ok(text)
}

/// The project of the window the program was started from.
fn project(name: &str, cx: &App) -> Result<PathBuf, Error> {
    script::project_root(cx).ok_or_else(|| failed(format!("{name}: there is no project open")))
}

fn hit_value(hit: Hit) -> Value {
    record([
        ("path", path_value(&hit.path)),
        ("file", Value::from(hit.file)),
        ("line", Value::Int(hit.line as i64 + 1)),
        ("col", Value::Int(hit.column as i64 + 1)),
        ("text", Value::from(hit.text)),
    ])
}

/// What a line of the file at `path` says, from 0, without the blanks
/// at its ends: nothing if the file cannot be read, or has no such line.
pub(crate) fn line_text(path: &Path, line: usize) -> String {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| text.lines().nth(line).map(|line| line.trim().to_string()))
        .unwrap_or_default()
}

/// A place of a list to go through, for a program: as `grep` gives them,
/// with what else the program that listed it said of it, and with which
/// of its list it is, from 0, if it is of one that is kept.
pub(crate) fn place(root: &Path, place: &crate::places::PlaceItem, index: Option<usize>) -> Value {
    let (path, text) = (place.path.clone(), place.text.clone());
    let fields = location(root, path, place.line, place.col, Some(text));
    let mut fields: Vec<Value> = fields.iter().cloned().collect();
    for (name, value) in &place.extra {
        fields.extend([Value::keyword(name), value.clone()]);
    }
    if let Some(index) = index {
        fields.extend([Value::keyword("index"), Value::Int(index as i64)]);
    }
    Value::list(fields)
}

/// How many chars of `line` come before the UTF-16 unit `column`, which
/// is how a language server counts a column.
pub(crate) fn utf16_to_chars(line: &str, column: usize) -> usize {
    let mut units = 0;
    let before = line.chars().take_while(|char| {
        units += char.len_utf16();
        units <= column
    });
    before.count()
}

/// A place for the `locations` hook: a line of a file, as `grep` gives
/// them, its text `label` when there is one. `line` and `column` count
/// from 0.
pub(crate) fn location(
    root: &Path,
    path: PathBuf,
    line: usize,
    column: usize,
    label: Option<String>,
) -> Value {
    let text = label.unwrap_or_else(|| line_text(&path, line));
    let file = path
        .strip_prefix(root)
        .unwrap_or(&path)
        .display()
        .to_string();
    hit_value(Hit {
        path,
        file,
        line,
        column,
        text,
    })
}

pub(crate) fn define_functions(interp: &mut Interp) {
    // ---- paths
    interp.define_native("path-name", 1, |_, args| {
        let name = Path::new(args[0].as_str()?).file_name();
        Ok(name.map_or(Value::Nil, |name| {
            Value::from(name.to_string_lossy().as_ref())
        }))
    });
    interp.define_native("path-parent", 1, |_, args| {
        let parent = Path::new(args[0].as_str()?).parent();
        // The parent of a bare name is nowhere, not the empty path.
        let parent = parent.filter(|parent| !parent.as_os_str().is_empty());
        Ok(parent.map_or(Value::Nil, path_value))
    });
    interp.define_native("path-join", Arity::at_least(1), |_, args| {
        let mut path = PathBuf::new();
        for part in args {
            path.push(part.as_str()?);
        }
        Ok(path_value(&path))
    });

    // (list-dir path [all]): what is in a directory, directories first,
    // without what git ignores unless `all`. Nothing, if it cannot be read.
    interp.define_native("list-dir", Arity::between(1, 2), |_, args| {
        let dir = Path::new(args[0].as_str()?);
        let entries = match args.get(1).is_some_and(Value::is_truthy) {
            true => search::list_dir_all(dir),
            false => search::list_dir(dir),
        };
        Ok(Value::list(entries.into_iter().map(|(path, is_dir)| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            record([
                ("name", Value::from(name.as_ref())),
                ("path", path_value(&path)),
                ("dir", Value::Bool(is_dir)),
            ])
        })))
    });

    // ---- changing what is on disk

    // (file-exists? path): whether there is a file, a directory or a link
    // there, even one to nowhere.
    interp.define_native("file-exists?", 1, |call, args| {
        let path = on_disk("file-exists?", &args[0], script::app(call)?)?;
        Ok(Value::Bool(path.symlink_metadata().is_ok()))
    });

    // (dir? path): whether there is a directory there, or a link to one.
    interp.define_native("dir?", 1, |call, args| {
        let path = on_disk("dir?", &args[0], script::app(call)?)?;
        Ok(Value::Bool(path.is_dir()))
    });

    // (rename-file from to): move a file or a directory. Nil once it is
    // done, or else what went wrong, the place being taken among it.
    interp.define_native("rename-file", 2, |call, args| {
        let cx = script::app(call)?;
        let from = on_disk("rename-file", &args[0], cx)?;
        let to = on_disk("rename-file", &args[1], cx)?;
        let (from, to) = (canonical(&from), canonical(&to));
        // The language servers say first what else is to change, unless
        // the move is one that will not be made.
        let dir = from.is_dir();
        if from.symlink_metadata().is_ok() && to.symlink_metadata().is_err() {
            script::in_workspace(cx, |workspace, window, cx| {
                workspace.will_rename(&from, &to, window, cx)
            });
        }
        match rename(&from, &to) {
            Ok(()) => {
                script::in_workspace(cx, |workspace, _, cx| {
                    workspace.renamed(&from, &to, cx);
                    workspace.did_rename(&from, &to, dir, cx);
                });
                Ok(Value::Nil)
            }
            Err(problem) => Ok(Value::from(problem)),
        }
    });

    // (file-info path): what is there, a link and not what it points to;
    // nil for nothing. See the top of this file.
    interp.define_native("file-info", 1, |call, args| {
        let path = on_disk("file-info", &args[0], script::app(call)?)?;
        Ok(match path.symlink_metadata() {
            Ok(meta) => info_value(&path, &meta),
            Err(_) => Value::Nil,
        })
    });

    // (copy-file from to [function]): a copy of a file, or of a directory
    // and all in it. Nil, or what went wrong; given a function, it is done
    // in the background and the function is called with that.
    interp.define_native("copy-file", Arity::between(2, 3), |call, args| {
        let cx = script::app(call)?;
        let from = on_disk("copy-file", &args[0], cx)?;
        let to = on_disk("copy-file", &args[1], cx)?;
        let Some(function) = args.get(2) else {
            return Ok(said(copy(&from, &to)));
        };
        let callback = callback("copy-file", function)?;
        script::in_background(
            cx,
            callback,
            move || copy(&from, &to),
            |done| vec![said(done)],
        );
        Ok(Value::Nil)
    });

    // (delete-file path [forever]): put a file or a directory in the
    // trash, or do away with it. Nil, or what went wrong.
    interp.define_native("delete-file", Arity::between(1, 2), |call, args| {
        let path = on_disk("delete-file", &args[0], script::app(call)?)?;
        if path.symlink_metadata().is_err() {
            return Ok(Value::from(format!(
                "{}: there is nothing there",
                path.display()
            )));
        }
        let done = match args.get(1).is_some_and(Value::is_truthy) {
            true => remove(&path).map_err(|error| error.to_string()),
            false => to_trash(&path).map_err(|error| error.to_string()),
        };
        Ok(said(
            done.map_err(|error| format!("{}: {error}", path.display())),
        ))
    });

    // (make-dir path): a directory, and the ones it is in. Nil, or what
    // went wrong.
    interp.define_native("make-dir", 1, |call, args| {
        let path = on_disk("make-dir", &args[0], script::app(call)?)?;
        Ok(said(
            std::fs::create_dir_all(&path).map_err(wrong_at(&path)),
        ))
    });

    // (make-file path): an empty file, never in the place of anything
    // that is there. Nil, or what went wrong.
    interp.define_native("make-file", 1, |call, args| {
        let path = on_disk("make-file", &args[0], script::app(call)?)?;
        let made = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map(drop);
        Ok(said(made.map_err(wrong_at(&path))))
    });

    // (make-link target path [hard]): a symbolic link at `path` that
    // points to `target`, as written, or a hard link to it. Nil, or what
    // went wrong.
    interp.define_native("make-link", Arity::between(2, 3), |call, args| {
        let cx = script::app(call)?;
        let path = on_disk("make-link", &args[1], cx)?;
        let made = match args.get(2).is_some_and(Value::is_truthy) {
            true => std::fs::hard_link(on_disk("make-link", &args[0], cx)?, &path),
            false => symlink(Path::new(args[0].as_str()?), &path),
        };
        Ok(said(made.map_err(wrong_at(&path))))
    });

    // (set-file-mode path mode): the permissions of a file, or of what a
    // link points to, as chmod: a number, or its octal digits as text.
    // Nil, or what went wrong.
    interp.define_native("set-file-mode", 2, |call, args| {
        let path = on_disk("set-file-mode", &args[0], script::app(call)?)?;
        let mode = file_mode(&args[1])?;
        Ok(said(set_mode(&path, mode).map_err(wrong_at(&path))))
    });

    // (spawn program arguments dir function): run a program. See the top
    // of this file.
    interp.define_native("spawn", 4, |call, args| {
        let program = args[0].as_str()?.to_string();
        let arguments = args[1]
            .to_vec()?
            .iter()
            .map(|argument| argument.as_str().map(str::to_string))
            .collect::<Result<Vec<_>, _>>()?;
        let callback = callback("spawn", &args[3])?;
        let cx = script::app(call)?;
        let dir = match &args[2] {
            Value::Nil => project("spawn", cx)?,
            dir => on_disk("spawn", dir, cx)?,
        };
        // The project's environment; med's own with no project.
        let cell =
            script::project_env(cx).unwrap_or_else(|| EnvCell::ready(ProjectEnv::inherited()));
        let values = |result: Result<Ran, String>| match result {
            Ok(done) => vec![done.into_value(), Value::Nil],
            Err(problem) => vec![Value::Nil, Value::from(problem)],
        };
        match cell.get() {
            Some(env) => script::in_background(
                cx,
                callback,
                move || run_program(&env, &program, &arguments, &dir),
                values,
            ),
            // Still being worked out, which can take minutes: wait for it
            // on a thread of its own, not one of the executor's.
            None => script::on_thread(
                cx,
                callback,
                move || run_program(&cell.wait(), &program, &arguments, &dir),
                values,
            ),
        }
        Ok(Value::Nil)
    });

    // ---- text

    // (regex-match pattern text): the first match of a regular expression,
    // as the text it matched and then each group's, nil for a group that
    // took no part; nil when nothing matches.
    interp.define_native("regex-match", 2, |_, args| {
        let regex = compiled("regex-match", &args[0])?;
        let found = regex.captures(args[1].as_str()?);
        Ok(found.map_or(Value::Nil, |groups| {
            Value::list(
                groups
                    .iter()
                    .map(|group| group.map_or(Value::Nil, |group| Value::from(group.as_str()))),
            )
        }))
    });

    // (regex-replace pattern text replacement): every match made the
    // replacement, in which `$1` and `${name}` are what a group matched.
    interp.define_native("regex-replace", 3, |_, args| {
        let regex = compiled("regex-replace", &args[0])?;
        let text = args[1].as_str()?;
        let replaced = regex.replace_all(text, args[2].as_str()?);
        Ok(Value::from(replaced.as_ref()))
    });

    // (walk-files function): every file of the project that git would not
    // ignore, as paths from its root.
    interp.define_native("walk-files", 1, |call, args| {
        let callback = callback("walk-files", &args[0])?;
        let cx = script::app(call)?;
        let root = project("walk-files", cx)?;
        script::in_background(
            cx,
            callback,
            move || search::walk_files(&root),
            |files| vec![Value::list(files.into_iter().map(Value::from))],
        );
        Ok(Value::Nil)
    });

    // (fuzzy query list limit): the texts of the list the query's letters
    // are found in, in order, best first. The texts are taken as paths:
    // letters in the name of the file count for more.
    //
    // (fuzzy query rows limit fields): the rows the query's letters are
    // found in, each row a list that goes name, value. `fields` is the
    // name, or the names, of what is looked in. Rows that fit as well as
    // each other stay in their order.
    interp.define_native("fuzzy", Arity::between(3, 4), |_, args| {
        let query = args[0].as_str()?;
        let items = args[1].to_vec()?;
        let limit = count("fuzzy", &args[2])?;
        let Some(fields) = args.get(3) else {
            let texts = items
                .iter()
                .map(|text| text.as_str().map(str::to_string))
                .collect::<Result<Vec<_>, _>>()?;
            let found = search::fuzzy_files(&texts, query, limit);
            return Ok(Value::list(found.into_iter().map(Value::from)));
        };
        let fields = match fields {
            Value::Nil => return Err(wrong("fuzzy", "the names of what to look in", fields)),
            Value::Pair(_) => fields.to_vec()?,
            one => vec![one.clone()],
        };
        let texts = items
            .iter()
            .map(|row| row_text(row, &fields))
            .collect::<Result<Vec<_>, _>>()?;
        let found = search::fuzzy_texts(&texts, query, limit);
        Ok(Value::list(
            found.into_iter().map(|index| items[index].clone()),
        ))
    });

    // (grep query limit function): the lines of the project's files that
    // match, as a regular expression if it is one. It waits a moment
    // first, and gives up without calling the function if another search
    // is asked for meanwhile: the last one asked for is the one answered.
    interp.define_native("grep", 3, |call, args| {
        let query = args[0].as_str()?.to_string();
        let limit = count("grep", &args[1])?;
        let callback = callback("grep", &args[2])?;
        let cx = script::app(call)?;
        let root = project("grep", cx)?;
        let caller = script::caller(cx);

        let cancel = Arc::new(AtomicBool::new(false));
        let script = cx.global_mut::<Script>();
        std::mem::replace(&mut script.search, cancel.clone()).store(true, Ordering::Relaxed);
        let executor = cx.background_executor().clone();
        cx.spawn(async move |cx| {
            executor.timer(SEARCH_DELAY).await;
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let flag = cancel.clone();
            let hits = executor
                .spawn(async move { search::grep(&root, &query, limit, &flag) })
                .await;
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let places = Value::list(hits.into_iter().map(hit_value));
            cx.update(|cx| script::call_back(caller, callback, vec![places], cx));
        })
        .detach();
        Ok(Value::Nil)
    });

    // (workspace-symbols query limit function): the symbols of the project
    // whose names match, as the language servers running find them, each
    // a place as `grep` gives them with the symbol's kind and name as its
    // text; none when no server running can look. As with `grep`, the last
    // one asked for is the one answered.
    interp.define_native("workspace-symbols", 3, |call, args| {
        let query = args[0].as_str()?.to_string();
        let limit = count("workspace-symbols", &args[1])?;
        let callback = callback("workspace-symbols", &args[2])?;
        let cx = script::app(call)?;
        let root = project("workspace-symbols", cx)?;
        let caller = script::caller(cx);
        let Some(lsp) = script::in_workspace(cx, |workspace, _, _| workspace.lsp()) else {
            return Err(failed("workspace-symbols: there is no window to look from"));
        };

        let cancel = Arc::new(AtomicBool::new(false));
        let script = cx.global_mut::<Script>();
        std::mem::replace(&mut script.search, cancel.clone()).store(true, Ordering::Relaxed);
        let executor = cx.background_executor().clone();
        cx.spawn(async move |cx| {
            executor.timer(SEARCH_DELAY).await;
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let request = cx.update(|cx| lsp.read(cx).workspace_symbols(&query));
            let found = match request {
                Some(request) => request.await,
                None => Vec::new(),
            };
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let places = Value::list(found.into_iter().take(limit).filter_map(|place| {
                let path = crate::lsp::uri_to_path(&place.location.uri)?;
                let start = place.location.range.start;
                let (line, column) = (start.line as usize, start.character as usize);
                Some(location(&root, path, line, column, place.label))
            }));
            cx.update(|cx| script::call_back(caller, callback, vec![places], cx));
        })
        .detach();
        Ok(Value::Nil)
    });

    // (structural-search pattern language limit [replacement] function):
    // the code of the project that has the pattern's shape, as `grep`'s
    // places with their ends, the text matched and what each variable
    // stands for; given a replacement, what each would be made, nil for
    // one a replace leaves. See `structural.rs`. As with `grep`, the last
    // one asked for is the one answered.
    interp.define_native("structural-search", Arity::between(4, 5), |call, args| {
        let cx = script::app(call)?;
        let pattern = pattern("structural-search", &args[0], &args[1], cx)?;
        let limit = count("structural-search", &args[2])?;
        let replacement = match args.len() {
            5 => Some(replacement("structural-search", &args[3], &pattern)?),
            _ => None,
        };
        let callback = callback("structural-search", args.last().unwrap())?;
        let root = project("structural-search", cx)?;
        let open = open_texts(cx);
        let caller = script::caller(cx);

        let cancel = Arc::new(AtomicBool::new(false));
        let script = cx.global_mut::<Script>();
        std::mem::replace(&mut script.search, cancel.clone()).store(true, Ordering::Relaxed);
        let executor = cx.background_executor().clone();
        cx.spawn(async move |cx| {
            executor.timer(SEARCH_DELAY).await;
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let flag = cancel.clone();
            let files = executor
                .spawn(async move { structural::search(&root, &pattern, &open, limit, &flag) })
                .await;
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let places = Value::list(files.iter().flat_map(|file| {
                file.found
                    .iter()
                    .map(|found| structural_place(file, found, replacement.as_ref()))
            }));
            cx.update(|cx| script::call_back(caller, callback, vec![places], cx));
        })
        .detach();
        Ok(Value::Nil)
    });

    // (structural-check pattern language [replacement]): nil when the
    // pattern, and the replacement given one, can be read, or else what is
    // wrong: for a program to show while they are being typed.
    interp.define_native("structural-check", Arity::between(2, 3), |call, args| {
        let cx = script::app(call)?;
        let source = args[0].as_str()?;
        let replacement = args.get(2).map(Value::as_str).transpose()?;
        let problem = match lang("structural-check", &args[1], cx)? {
            Err(problem) => Some(problem),
            Ok(lang) => match structural::Pattern::new(source, lang) {
                Err(problem) => Some(problem),
                Ok(pattern) => replacement.and_then(|replacement| {
                    structural::Replacement::new(replacement, &pattern).err()
                }),
            },
        };
        Ok(problem.map_or(Value::Nil, Value::from))
    });

    // (structural-replace pattern replacement language [places] function):
    // every match of the pattern in the project made the replacement, or
    // only those of `places`, as `structural-search` gave them; in the
    // tabs that have the files and on disk for the rest. A match in
    // another is left for the next replace. The function is called with
    // `(:changes :files :skipped)`, `:skipped` the matches left as they
    // are: in a file that changed while they were being found, or with a
    // comment in no variable, which the replacement would lose.
    interp.define_native("structural-replace", Arity::between(4, 5), |call, args| {
        let cx = script::app(call)?;
        let pattern = pattern("structural-replace", &args[0], &args[2], cx)?;
        let replacement = replacement("structural-replace", &args[1], &pattern)?;
        let chosen = match args.len() {
            5 => Some(chosen_places(&args[3])?),
            _ => None,
        };
        let callback = callback("structural-replace", args.last().unwrap())?;
        let root = project("structural-replace", cx)?;
        let open = open_texts(cx);
        let caller = script::caller(cx);
        let work = cx.background_executor().spawn(async move {
            let never = AtomicBool::new(false);
            let files = structural::search(&root, &pattern, &open, usize::MAX, &never);
            structural::edits(files, &replacement, chosen.as_deref())
        });
        cx.spawn(async move |cx| {
            let edits = work.await;
            cx.update(|cx| {
                let replaced = caller.origin.as_ref().and_then(|origin| {
                    script::in_origin(origin, cx, |workspace, window, cx| {
                        structural::apply(workspace, edits, window, cx)
                    })
                });
                let done = replaced.map_or(Value::Nil, |replaced| {
                    record([
                        ("changes", Value::Int(replaced.changes as i64)),
                        ("files", Value::Int(replaced.files as i64)),
                        ("skipped", Value::Int(replaced.skipped as i64)),
                    ])
                });
                script::call_back(caller, callback, vec![done], cx);
            });
        })
        .detach();
        Ok(Value::Nil)
    });

    // (git what argument... function): see the top of this file.
    interp.define_native("git", Arity::at_least(2), |call, args| {
        let [what, params @ .., last] = args else {
            unreachable!("git takes at least two arguments");
        };
        let callback = callback("git", last)?;
        let job = git_job(what, params)?;
        let cx = script::app(call)?;
        let root = project("git", cx)?;
        script::in_background(
            cx,
            callback,
            move || {
                let repo = Repo::discover(&root).context("not a git repository")?;
                job(&repo)
            },
            |result| match result {
                Ok(reply) => vec![reply.into_value(), Value::Nil],
                Err(error) => vec![Value::Nil, Value::from(format!("{error:#}"))],
            },
        );
        Ok(Value::Nil)
    });
}

/// A pattern for `structural-search` or `structural-replace`, of the
/// language a program named, or of the tab up's for nil.
fn pattern(
    name: &str,
    source: &Value,
    language: &Value,
    cx: &mut App,
) -> Result<structural::Pattern, Error> {
    let lang = lang(name, language, cx)?.map_err(|problem| failed(format!("{name}: {problem}")))?;
    structural::Pattern::new(source.as_str()?, lang)
        .map_err(|problem| failed(format!("{name}: {problem}")))
}

/// The language a program named, or the tab up's for nil; what is wrong
/// when there is none such.
fn lang(
    name: &str,
    language: &Value,
    cx: &mut App,
) -> Result<Result<&'static syntax::LangInfo, String>, Error> {
    let lang = match language {
        Value::Nil => script::in_workspace(cx, |workspace, _, cx| {
            workspace.active_editor()?.read(cx).lang
        })
        .flatten(),
        other => {
            let language = word(other).ok_or_else(|| wrong(name, "a language", other))?;
            syntax::lang_named(&language)
        }
    };
    Ok(lang.ok_or_else(|| match language {
        Value::Nil => "the tab up is of no language".to_string(),
        other => format!("there is no such language: {other}"),
    }))
}

/// The text of each file open in a tab of the program's window.
fn open_texts(cx: &mut App) -> HashMap<PathBuf, String> {
    script::in_workspace(cx, |workspace, _, cx| workspace.open_texts(cx)).unwrap_or_default()
}

/// A match of `structural-search`: where it starts, as `grep` gives it,
/// where it ends, what it is, and what each variable stands for there.
/// A replacement for a pattern a program gave.
fn replacement(
    name: &str,
    source: &Value,
    pattern: &structural::Pattern,
) -> Result<structural::Replacement, Error> {
    structural::Replacement::new(source.as_str()?, pattern)
        .map_err(|problem| failed(format!("{name}: {problem}")))
}

/// The matches a program chose, as `structural-search` gave them.
fn chosen_places(places: &Value) -> Result<Vec<structural::Chosen>, Error> {
    let at = |fields: &[Value], key: &str| -> Result<usize, Error> {
        match field(fields, key) {
            Some(Value::Int(n)) if *n >= 1 => Ok(*n as usize - 1),
            other => Err(wrong(
                "structural-replace",
                &format!("a place with {key}"),
                other.unwrap_or(&Value::Nil),
            )),
        }
    };
    places
        .to_vec()?
        .iter()
        .map(|place| {
            let fields = place.to_vec()?;
            let path = match field(&fields, "path") {
                Some(path) => PathBuf::from(path.as_str()?),
                None => return Err(wrong("structural-replace", "a place with :path", place)),
            };
            Ok(structural::Chosen {
                path,
                start: (at(&fields, "line")?, at(&fields, "col")?),
                end: (at(&fields, "end-line")?, at(&fields, "end-col")?),
            })
        })
        .collect()
}

fn structural_place(
    file: &structural::FileFound,
    found: &structural::Found,
    replacement: Option<&structural::Replacement>,
) -> Value {
    let text = &file.text;
    let (line, column, _) = structural::place(text, found.range.start);
    let (end_line, end_column, _) = structural::place(text, found.range.end);
    let line_text = text.lines().nth(line).unwrap_or_default();
    let captures = Value::list(
        found
            .captures
            .iter()
            .flat_map(|(name, range)| [Value::keyword(name), Value::from(&text[range.clone()])]),
    );
    let place = record([
        ("path", path_value(&file.path)),
        ("file", Value::from(file.file.as_str())),
        ("line", Value::Int(line as i64 + 1)),
        ("col", Value::Int(column as i64 + 1)),
        ("end-line", Value::Int(end_line as i64 + 1)),
        ("end-col", Value::Int(end_column as i64 + 1)),
        (
            "text",
            Value::from(line_text.trim().chars().take(200).collect::<String>()),
        ),
        ("match", Value::from(&text[found.range.clone()])),
        ("captures", captures),
    ]);
    match replacement {
        None => place,
        Some(replacement) => {
            let made = match found.loses_comments {
                true => Value::Nil,
                false => Value::from(replacement.fill(found, text)),
            };
            let mut fields = place.to_vec().unwrap_or_default();
            fields.extend([Value::keyword("replacement"), made]);
            Value::list(fields)
        }
    }
}

/// A regular expression a program gave; one that is none is its mistake.
fn compiled(name: &str, value: &Value) -> Result<regex::Regex, Error> {
    regex::Regex::new(value.as_str()?).map_err(|error| failed(format!("{name}: {error}")))
}

// ---- files -------------------------------------------------------------

/// A path a program gave: from the top, or else the project's.
fn on_disk(name: &str, value: &Value, cx: &App) -> Result<PathBuf, Error> {
    let path = PathBuf::from(value.as_str()?);
    if path.as_os_str().is_empty() {
        return Err(failed(format!("{name}: an empty path is nowhere")));
    }
    match path.is_absolute() {
        true => Ok(path),
        false => Ok(project(name, cx)?.join(path)),
    }
}

/// `path`, with the directory it is in as tabs have it: a link at the end
/// is left as it is, for it is what moves.
fn canonical(path: &Path) -> PathBuf {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return path.to_path_buf();
    };
    match parent.canonicalize() {
        Ok(parent) => parent.join(name),
        Err(_) => path.to_path_buf(),
    }
}

/// Move `from` to `to`, unless something is there already. On a disk that
/// does not tell `a` from `A`, `to` may be `from` by another name.
fn rename(from: &Path, to: &Path) -> Result<(), String> {
    let source = from
        .symlink_metadata()
        .map_err(|error| format!("{}: {error}", from.display()))?;
    if let Ok(there) = to.symlink_metadata()
        && !same_file(&source, &there)
    {
        return Err(format!(
            "{}: there is something there already",
            to.display()
        ));
    }
    std::fs::rename(from, to)
        .map_err(|error| format!("{} → {}: {error}", from.display(), to.display()))
}

/// Put `path` in the trash, by the way that asks for no more permission.
#[cfg(not(test))]
fn to_trash(path: &Path) -> Result<(), trash::Error> {
    #[allow(unused_mut)]
    let mut context = trash::TrashContext::default();
    #[cfg(target_os = "macos")]
    {
        use trash::macos::{DeleteMethod, TrashContextExtMacos as _};
        context.set_delete_method(DeleteMethod::NsFileManager);
    }
    context.delete(path)
}

/// Tests would fill the trash of whoever runs them: theirs are gone.
#[cfg(test)]
fn to_trash(path: &Path) -> Result<(), std::io::Error> {
    remove(path)
}

/// Do away with `path`, and all in it if it is a directory; a link goes,
/// and not what it points to.
fn remove(path: &Path) -> std::io::Result<()> {
    match path.symlink_metadata()?.is_dir() {
        true => std::fs::remove_dir_all(path),
        false => std::fs::remove_file(path),
    }
}

/// What the functions that change the disk give back: nil, or what went
/// wrong.
fn said(done: Result<(), String>) -> Value {
    match done {
        Ok(()) => Value::Nil,
        Err(problem) => Value::from(problem),
    }
}

fn info_value(path: &Path, meta: &std::fs::Metadata) -> Value {
    let kind = meta.file_type();
    let kind = match () {
        _ if kind.is_symlink() => "link",
        _ if kind.is_dir() => "dir",
        _ if kind.is_file() => "file",
        _ => "other",
    };
    let modified =
        meta.modified()
            .ok()
            .map(|time| match time.duration_since(std::time::UNIX_EPOCH) {
                Ok(since) => since.as_secs() as i64,
                Err(before) => -(before.duration().as_secs() as i64),
            });
    let target = std::fs::read_link(path).ok();
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let unix = unix_info(meta);
    let int = |value: Option<u64>| value.map_or(Value::Nil, |value| Value::Int(value as i64));
    record([
        ("name", Value::from(name.as_ref())),
        ("path", path_value(path)),
        ("kind", Value::symbol(kind)),
        ("dir", Value::Bool(path.is_dir())),
        ("size", Value::Int(meta.len() as i64)),
        ("modified", modified.map_or(Value::Nil, Value::Int)),
        ("mode", int(unix.map(|unix| unix.mode))),
        ("links", int(unix.map(|unix| unix.links))),
        ("uid", int(unix.map(|unix| unix.uid))),
        ("gid", int(unix.map(|unix| unix.gid))),
        ("target", target.as_deref().map_or(Value::Nil, path_value)),
    ])
}

/// What only a unix system tells of a file.
#[derive(Clone, Copy)]
struct UnixInfo {
    mode: u64,
    links: u64,
    uid: u64,
    gid: u64,
}

#[cfg(unix)]
fn unix_info(meta: &std::fs::Metadata) -> Option<UnixInfo> {
    use std::os::unix::fs::MetadataExt;
    Some(UnixInfo {
        mode: u64::from(meta.mode() & 0o7777),
        links: meta.nlink(),
        uid: u64::from(meta.uid()),
        gid: u64::from(meta.gid()),
    })
}

#[cfg(not(unix))]
fn unix_info(_: &std::fs::Metadata) -> Option<UnixInfo> {
    None
}

/// Copy `from` to `to`, unless something is there already: a directory
/// with all in it, links as links, each file with the time it was last
/// changed.
fn copy(from: &Path, to: &Path) -> Result<(), String> {
    let meta = from
        .symlink_metadata()
        .map_err(|error| format!("{}: {error}", from.display()))?;
    if to.symlink_metadata().is_ok() {
        return Err(format!(
            "{}: there is something there already",
            to.display()
        ));
    }
    if meta.is_dir()
        && let Ok(source) = from.canonicalize()
        && canonical(to).starts_with(&source)
    {
        return Err(format!(
            "{} → {}: a directory cannot be copied into itself",
            from.display(),
            to.display()
        ));
    }
    copy_entry(from, to, &meta)
}

/// What went wrong with a path, as the functions that change the disk say it.
fn wrong_at(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |error| format!("{}: {error}", path.display())
}

fn copy_entry(from: &Path, to: &Path, meta: &std::fs::Metadata) -> Result<(), String> {
    let wrong = wrong_at;
    let kind = meta.file_type();
    if kind.is_symlink() {
        let target = std::fs::read_link(from).map_err(wrong(from))?;
        return symlink(&target, to).map_err(wrong(to));
    }
    if kind.is_dir() {
        std::fs::create_dir(to).map_err(wrong(to))?;
        let entries = std::fs::read_dir(from).map_err(wrong(from))?;
        for entry in entries {
            let entry = entry.map_err(wrong(from))?;
            let meta = entry
                .path()
                .symlink_metadata()
                .map_err(wrong(&entry.path()))?;
            copy_entry(&entry.path(), &to.join(entry.file_name()), &meta)?;
        }
        // After what is in it, which a directory without the permission
        // to write in it would keep out.
        std::fs::set_permissions(to, meta.permissions()).map_err(wrong(to))?;
        keep_time(to, meta);
        return Ok(());
    }
    if kind.is_file() {
        std::fs::copy(from, to).map_err(wrong(from))?;
        keep_time(to, meta);
        return Ok(());
    }
    Err(format!(
        "{}: only files, directories and links are copied",
        from.display()
    ))
}

/// Give the copy the time its original was last changed, if the system
/// lets it: the copy is no less a copy without.
fn keep_time(path: &Path, meta: &std::fs::Metadata) {
    if let Ok(modified) = meta.modified()
        && let Ok(file) = std::fs::File::open(path)
    {
        let _ = file.set_modified(modified);
    }
}

#[cfg(unix)]
fn symlink(target: &Path, path: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, path)
}

#[cfg(not(unix))]
fn symlink(_: &Path, _: &Path) -> std::io::Result<()> {
    Err(std::io::Error::other("links are made only on unix"))
}

/// The permissions `set-file-mode` was given: a number, or octal digits.
fn file_mode(value: &Value) -> Result<u32, Error> {
    let mode = match value {
        Value::Int(mode) => u32::try_from(*mode).ok(),
        Value::Str(digits) => u32::from_str_radix(digits, 8).ok(),
        _ => None,
    };
    mode.filter(|mode| *mode <= 0o7777)
        .ok_or_else(|| wrong("set-file-mode", "permissions, as 493 or \"755\"", value))
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_mode(_: &Path, _: u32) -> std::io::Result<()> {
    Err(std::io::Error::other("permissions are set only on unix"))
}

// ---- programs ----------------------------------------------------------

/// How a program `spawn`ed ended, still as it left the thread that ran it.
struct Ran {
    status: Option<i32>,
    out: String,
    err: String,
}

impl Ran {
    fn into_value(self) -> Value {
        record([
            (
                "status",
                self.status
                    .map_or(Value::Nil, |code| Value::Int(code.into())),
            ),
            ("out", Value::from(self.out)),
            ("err", Value::from(self.err)),
        ])
    }
}

fn run_program(
    env: &ProjectEnv,
    program: &str,
    arguments: &[String],
    dir: &Path,
) -> Result<Ran, String> {
    let output = env
        .command(program)
        .args(arguments)
        .current_dir(dir)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| format!("{program}: {error}"))?;
    Ok(Ran {
        status: output.status.code(),
        out: String::from_utf8_lossy(&output.stdout).into_owned(),
        err: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

#[cfg(unix)]
fn same_file(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    a.dev() == b.dev() && a.ino() == b.ino()
}

#[cfg(not(unix))]
fn same_file(_: &std::fs::Metadata, _: &std::fs::Metadata) -> bool {
    false
}

// ---- git ---------------------------------------------------------------

/// What git came back with, still as it left the thread that asked.
enum Reply {
    Text(String),
    Status(PathBuf, Vec<FileStatus>),
    Head(PathBuf, Head),
    Branches(Vec<Branch>),
    Remotes(Vec<RemoteBranch>),
    Tags(Vec<Tag>),
    Blame(Vec<BlameLine>),
    Commits(Vec<Commit>),
    Stashes(Vec<Stash>),
    Overview(PathBuf, Overview),
    Changes(Changes),
    /// Commits, whether to draw the lines of their graph, and how many of
    /// the first are there only for the lanes they start.
    Graph(Vec<Commit>, bool, usize),
    CommitFiles(PathBuf, String, Vec<ChangedFile>),
    /// A file with conflicts as the ancestor, ours and theirs have it.
    Sides([Option<String>; 3]),
}

type Job = Box<dyn FnOnce(&Repo) -> anyhow::Result<Reply> + Send>;

fn letter(letter: char) -> Value {
    Value::from(letter.to_string())
}

fn file_value(root: &Path, file: &FileStatus) -> Value {
    record([
        ("path", path_value(&root.join(&file.path))),
        ("file", Value::from(file.path.as_str())),
        ("index", letter(file.index)),
        ("worktree", letter(file.worktree)),
        ("staged", Value::Bool(file.has_staged())),
        ("unstaged", Value::Bool(file.has_unstaged())),
        ("untracked", Value::Bool(file.is_untracked())),
        ("conflicted", Value::Bool(file.is_conflicted())),
        ("orig", text_or_nil(file.orig_path.as_deref())),
    ])
}

/// One of `'status`'s files, given back to say which file is meant.
fn file_status(value: &Value) -> Result<FileStatus, Error> {
    let not_a_file = || wrong("git", "one of the files of 'status", value);
    let fields = value.to_vec().map_err(|_| not_a_file())?;
    let field = |name: &str| {
        let key = Value::keyword(name);
        let at = fields.chunks(2).find(|pair| pair[0] == key);
        at.and_then(|pair| pair.get(1))
    };
    let text = |name: &str| match field(name) {
        Some(Value::Str(text)) => Ok(text.to_string()),
        _ => Err(not_a_file()),
    };
    let letter = |name: &str| text(name)?.chars().next().ok_or_else(not_a_file);
    Ok(FileStatus {
        path: text("file")?,
        orig_path: text("orig").ok(),
        index: letter("index")?,
        worktree: letter("worktree")?,
    })
}

fn head_value(root: &Path, head: Head) -> Value {
    let step = |pick: fn((usize, usize)) -> usize| {
        let step = head.progress.and_then(|progress| progress.step);
        step.map_or(Value::Nil, |step| Value::Int(pick(step) as i64))
    };
    record([
        ("name", Value::from(head.name)),
        ("detached", Value::Bool(head.detached)),
        ("upstream", text_or_nil(head.upstream.as_deref())),
        ("ahead", Value::Int(head.ahead as i64)),
        ("behind", Value::Int(head.behind as i64)),
        ("root", path_value(root)),
        (
            "doing",
            head.progress.map_or(Value::Nil, |progress| {
                Value::symbol(progress.operation.name())
            }),
        ),
        ("step", step(|step| step.0)),
        ("steps", step(|step| step.1)),
    ])
}

fn files_value(root: &Path, files: &[FileStatus]) -> Value {
    Value::list(files.iter().map(|file| file_value(root, file)))
}

fn branches_value(branches: Vec<Branch>) -> Value {
    Value::list(branches.into_iter().map(|branch| {
        record([
            ("name", Value::from(branch.name)),
            ("current", Value::Bool(branch.current)),
            ("upstream", text_or_nil(branch.upstream.as_deref())),
            ("track", Value::from(branch.track)),
            ("date", Value::from(branch.date)),
            ("subject", Value::from(branch.subject)),
        ])
    }))
}

fn remotes_value(branches: Vec<RemoteBranch>) -> Value {
    Value::list(branches.into_iter().map(|branch| {
        record([
            ("name", Value::from(branch.name)),
            ("remote", Value::from(branch.remote)),
            ("branch", Value::from(branch.branch)),
            ("date", Value::from(branch.date)),
            ("subject", Value::from(branch.subject)),
        ])
    }))
}

fn tags_value(tags: Vec<Tag>) -> Value {
    Value::list(tags.into_iter().map(|tag| {
        record([
            ("name", Value::from(tag.name)),
            ("annotated", Value::Bool(tag.annotated)),
            ("date", Value::from(tag.date)),
            ("subject", Value::from(tag.subject)),
        ])
    }))
}

fn blame_value(lines: Vec<BlameLine>) -> Value {
    Value::list(lines.into_iter().map(|line| {
        let committed = line.is_committed();
        let short = line.hash.get(..8).unwrap_or(&line.hash);
        let (previous, previous_path) = match &line.previous {
            Some((hash, path)) => (Value::from(hash.as_str()), Value::from(path.as_str())),
            None => (Value::Nil, Value::Nil),
        };
        record([
            ("hash", text_or_nil(committed.then_some(line.hash.as_str()))),
            ("short", text_or_nil(committed.then_some(short))),
            ("author", Value::from(line.author.as_str())),
            ("date", Value::from(line.date.as_str())),
            ("summary", Value::from(line.summary.as_str())),
            ("path", Value::from(line.path.as_str())),
            ("previous", previous),
            ("previous-path", previous_path),
            ("text", Value::from(line.text.as_str())),
        ])
    }))
}

fn commit_value(commit: Commit) -> Value {
    record([
        ("hash", Value::from(commit.hash)),
        ("short", Value::from(commit.short)),
        ("author", Value::from(commit.author)),
        ("date", Value::from(commit.date)),
        ("refs", Value::from(commit.refs)),
        ("subject", Value::from(commit.subject)),
        (
            "parents",
            Value::list(commit.parents.into_iter().map(Value::from)),
        ),
    ])
}

fn commits_value(commits: Vec<Commit>) -> Value {
    Value::list(commits.into_iter().map(commit_value))
}

/// Each commit with its row of the graph: `:graph` the text, `:lanes`
/// which parts of it are in which lane's color, `((start end lane) ...)`
/// in chars. Not drawn, the row is only a `●`, with no lane. The first
/// `skip` are drawn, for the lanes that run on from them, and left out.
fn graph_value(commits: Vec<Commit>, drawn: bool, skip: usize) -> Value {
    let rows = if drawn {
        med_git::graph(
            commits
                .iter()
                .map(|commit| (commit.hash.as_str(), commit.parents.as_slice())),
        )
    } else {
        vec![vec![('●', None)]; commits.len()]
    };
    Value::list(
        commits
            .into_iter()
            .zip(rows)
            .skip(skip)
            .map(|(commit, row)| {
                let text: String = row.iter().map(|(char, _)| char).collect();
                let mut lanes: Vec<(usize, usize, usize)> = Vec::new();
                for (at, (_, lane)) in row.iter().enumerate() {
                    let Some(lane) = *lane else { continue };
                    match lanes.last_mut() {
                        Some((_, end, last)) if *end == at && *last == lane => *end += 1,
                        _ => lanes.push((at, at + 1, lane)),
                    }
                }
                let lanes = lanes.into_iter().map(|(start, end, lane)| {
                    Value::list([start, end, lane].map(|n| Value::Int(n as i64)))
                });
                let mut fields = commit_value(commit).to_vec().unwrap_or_default();
                fields.extend([
                    Value::keyword("graph"),
                    Value::from(text),
                    Value::keyword("lanes"),
                    Value::list(lanes),
                ]);
                Value::list(fields)
            }),
    )
}

fn changed_files_value(root: &Path, files: Vec<ChangedFile>) -> Value {
    Value::list(files.into_iter().map(|file| {
        record([
            ("status", Value::from(file.status)),
            ("path", path_value(&root.join(&file.path))),
            ("file", Value::from(file.path)),
            ("orig", text_or_nil(file.orig_path.as_deref())),
        ])
    }))
}

fn stashes_value(stashes: Vec<Stash>) -> Value {
    Value::list(stashes.into_iter().map(|stash| {
        record([
            ("index", Value::Int(stash.index as i64)),
            ("date", Value::from(stash.date)),
            ("message", Value::from(stash.message)),
        ])
    }))
}

impl Reply {
    fn into_value(self) -> Value {
        match self {
            Reply::Text(text) => Value::from(text),
            Reply::Status(root, files) => files_value(&root, &files),
            Reply::Head(root, head) => head_value(&root, head),
            Reply::Branches(branches) => branches_value(branches),
            Reply::Remotes(branches) => remotes_value(branches),
            Reply::Tags(tags) => tags_value(tags),
            Reply::Blame(lines) => blame_value(lines),
            Reply::Commits(commits) => commits_value(commits),
            Reply::Stashes(stashes) => stashes_value(stashes),
            Reply::Changes(changes) => changes_value(changes),
            Reply::Graph(commits, drawn, skip) => graph_value(commits, drawn, skip),
            Reply::CommitFiles(root, message, files) => record([
                ("message", Value::from(message)),
                ("files", changed_files_value(&root, files)),
            ]),
            Reply::Sides([base, ours, theirs]) => record([
                ("base", text_or_nil(base.as_deref())),
                ("ours", text_or_nil(ours.as_deref())),
                ("theirs", text_or_nil(theirs.as_deref())),
            ]),
            Reply::Overview(root, overview) => record([
                ("head", head_value(&root, overview.head)),
                ("files", files_value(&root, &overview.files)),
                ("branches", branches_value(overview.branches)),
                ("remotes", remotes_value(overview.remotes)),
                ("tags", tags_value(overview.tags)),
                ("commits", commits_value(overview.commits)),
                ("stashes", stashes_value(overview.stashes)),
            ]),
        }
    }
}

/// `(:diff :staged :unstaged :lines :hunks)`: see `'changes`.
fn changes_value(changes: Changes) -> Value {
    let numbers = |lines: &[usize]| Value::list(lines.iter().map(|&line| Value::Int(line as i64)));
    let side = |staged: bool| Value::symbol(if staged { "staged" } else { "unstaged" });
    let lines = changes
        .lines
        .iter()
        .map(|(at, place)| {
            Value::list(vec![
                Value::Int(*at as i64),
                side(place.staged),
                numbers(&place.lines),
            ])
        })
        .collect::<Vec<_>>();
    let hunks = changes
        .hunks
        .iter()
        .map(|hunk| {
            record([
                ("from", Value::Int(hunk.from as i64)),
                ("to", Value::Int(hunk.to as i64)),
                (
                    "staged",
                    Value::symbol(match hunk.staged {
                        med_git::Staged::Yes => "yes",
                        med_git::Staged::No => "no",
                        med_git::Staged::Partly => "partly",
                    }),
                ),
                ("stage", numbers(&hunk.stage)),
                ("unstage", numbers(&hunk.unstage)),
            ])
        })
        .collect::<Vec<_>>();
    record([
        ("diff", Value::from(changes.diff)),
        ("staged", Value::from(changes.staged)),
        ("unstaged", Value::from(changes.unstaged)),
        ("lines", Value::list(lines)),
        ("hunks", Value::list(hunks)),
    ])
}

/// How a diff's lines are to be applied: 'stage, 'unstage or 'discard.
fn apply_how(how: &Value) -> Option<Apply> {
    match word(how).as_deref() {
        Some("stage") => Some(Apply::Stage),
        Some("unstage") => Some(Apply::Unstage),
        Some("discard") => Some(Apply::Discard),
        _ => None,
    }
}

/// What is to be done in the repository for `(git what params...)`.
fn git_job(what: &Value, params: &[Value]) -> Result<Job, Error> {
    let what = word(what).ok_or_else(|| wrong("git", "what to do, as a name", what))?;
    let expects = |described: &str| {
        failed(format!(
            "git {what}: expected {described}, then the function to call"
        ))
    };
    let text = |value: &Value, described: &str| match value {
        Value::Str(text) => Ok(text.to_string()),
        _ => Err(expects(described)),
    };
    let index = |value: &Value, described: &str| match value {
        Value::Int(index) if *index >= 0 => Ok(*index as usize),
        _ => Err(expects(described)),
    };
    // Something git does and has something to say about.
    fn said(run: impl FnOnce(&Repo) -> anyhow::Result<String> + Send + 'static) -> Job {
        Box::new(move |repo| run(repo).map(Reply::Text))
    }
    // Something git does in silence.
    fn done(run: impl FnOnce(&Repo) -> anyhow::Result<()> + Send + 'static) -> Job {
        Box::new(move |repo| run(repo).map(|()| Reply::Text(String::new())))
    }

    Ok(match (what.as_str(), params) {
        ("status", []) => Box::new(|repo| Ok(Reply::Status(repo.root.clone(), repo.status()?))),
        ("head", []) => Box::new(|repo| Ok(Reply::Head(repo.root.clone(), repo.head()?))),
        ("branches", []) => Box::new(|repo| Ok(Reply::Branches(repo.branches()?))),
        ("remotes", []) => Box::new(|repo| Ok(Reply::Remotes(repo.remote_branches()?))),
        ("tags", []) => Box::new(|repo| Ok(Reply::Tags(repo.tags()?))),
        ("blame", [path, revision]) => {
            let described = "a path, and a revision or nil";
            let path = text(path, described)?;
            let revision = match revision {
                Value::Nil => None,
                revision => Some(text(revision, described)?),
            };
            Box::new(move |repo| Ok(Reply::Blame(repo.blame(&path, revision.as_deref())?)))
        }
        ("log", [revision, limit]) => {
            let revision = match revision {
                Value::Nil => None,
                revision => Some(text(revision, "a revision or nil, and a count")?),
            };
            let limit = index(limit, "a revision or nil, and a count")?;
            Box::new(move |repo| Ok(Reply::Commits(repo.log(revision.as_deref(), limit)?)))
        }
        ("log-graph", [options]) => {
            let described = "(:branch :author :text :path :skip :limit :graph)";
            let fields = match options {
                Value::Nil => Vec::new(),
                options => options.to_vec().map_err(|_| expects(described))?,
            };
            let words = |key: &str| match field(&fields, key) {
                None => Ok(None),
                Some(Value::Str(text)) => Ok(Some(text.to_string())),
                Some(_) => Err(expects(described)),
            };
            let count = |key: &str, default: usize| match field(&fields, key) {
                None => Ok(default),
                Some(value) => index(value, described),
            };
            let query = LogQuery {
                branch: words("branch")?,
                author: words("author")?,
                text: words("text")?,
                path: words("path")?,
                skip: count("skip", 0)?,
                limit: count("limit", 100)?,
            };
            let drawn = field(&fields, "graph").is_none_or(Value::is_truthy);
            // The lines that come into the first listed are those of the
            // commits above it: drawn from the first of all, the rows are
            // as they are with none left out.
            Box::new(move |repo| {
                if !drawn {
                    return Ok(Reply::Graph(repo.log_query(&query)?, false, 0));
                }
                let all = LogQuery {
                    skip: 0,
                    limit: query.skip + query.limit,
                    ..query.clone()
                };
                Ok(Reply::Graph(repo.log_query(&all)?, true, query.skip))
            })
        }
        ("commit-files", [revision]) => {
            let revision = text(revision, "a revision")?;
            Box::new(move |repo| {
                let (message, files) = repo.commit_files(&revision)?;
                Ok(Reply::CommitFiles(repo.root.clone(), message, files))
            })
        }
        ("commit-diff", [revision, file, orig]) => {
            let described = "a revision, a file in it, and what it was called before or nil";
            let (revision, file) = (text(revision, described)?, text(file, described)?);
            let orig = match orig {
                Value::Nil => None,
                orig => Some(text(orig, described)?),
            };
            said(move |repo| repo.commit_file_diff(&revision, &file, orig.as_deref()))
        }
        ("conflict-sides", [file]) => {
            let file = text(file, "a file's path in the repository")?;
            Box::new(move |repo| {
                let side = |stage| repo.stage_text(stage, &file);
                Ok(Reply::Sides([side(1), side(2), side(3)]))
            })
        }
        ("stashes", []) => Box::new(|repo| Ok(Reply::Stashes(repo.stashes()?))),
        ("overview", [limit]) => {
            let limit = index(limit, "a count of commits")?;
            Box::new(move |repo| Ok(Reply::Overview(repo.root.clone(), repo.overview(limit)?)))
        }

        ("diff", [file, staged]) => {
            let (file, staged) = (file_status(file)?, staged.is_truthy());
            said(move |repo| repo.diff_file(&file, staged))
        }
        ("changes", [file]) => {
            let file = file_status(file)?;
            Box::new(move |repo| Ok(Reply::Changes(repo.changes(&file)?)))
        }
        ("diff-all", []) => said(|repo| repo.diff_all()),
        ("show", [revision]) => {
            let revision = text(revision, "a revision")?;
            said(move |repo| repo.show(&revision))
        }
        ("stash-show", [stash]) => {
            let stash = index(stash, "which stash")?;
            said(move |repo| repo.stash_show(stash))
        }

        ("message", [revision]) => {
            let revision = text(revision, "a revision")?;
            said(move |repo| repo.message(&revision))
        }

        ("apply", [diff, from, to, how]) => {
            let described = "a diff, the lines from and to, and 'stage, 'unstage or 'discard";
            let diff = text(diff, described)?;
            let lines = index(from, described)?..index(to, described)?;
            let how = apply_how(how).ok_or_else(|| expects(described))?;
            done(move |repo| repo.apply_lines(&diff, lines, how))
        }
        // Some lines of the diff, not one after the other: a list of them.
        ("apply", [diff, lines, how]) => {
            let described = "a diff, a list of its lines, and 'stage, 'unstage or 'discard";
            let diff = text(diff, described)?;
            let lines = lines
                .to_vec()
                .map_err(|_| expects(described))?
                .iter()
                .map(|line| index(line, described))
                .collect::<Result<Vec<usize>, _>>()?;
            let how = apply_how(how).ok_or_else(|| expects(described))?;
            done(move |repo| repo.apply_lines(&diff, lines, how))
        }
        ("take", [path, side]) => {
            let described = "a path, and 'ours or 'theirs";
            let path = text(path, described)?;
            let theirs = match word(side).as_deref() {
                Some("ours") => false,
                Some("theirs") => true,
                _ => return Err(expects(described)),
            };
            done(move |repo| repo.take(&path, theirs))
        }
        ("stage", [path]) => {
            let path = text(path, "a path")?;
            done(move |repo| repo.stage(&path))
        }
        ("unstage", [path]) => {
            let path = text(path, "a path")?;
            done(move |repo| repo.unstage(&path))
        }
        ("stage-all", []) => done(|repo| repo.stage_all()),
        ("unstage-all", []) => done(|repo| repo.unstage_all()),
        ("discard", [file]) => {
            let file = file_status(file)?;
            done(move |repo| repo.discard(&file))
        }
        ("commit", [message]) => {
            let message = text(message, "a message")?;
            said(move |repo| repo.commit(&message, false))
        }
        ("amend", [message]) => {
            let message = text(message, "a message")?;
            said(move |repo| repo.commit(&message, true))
        }
        ("checkout", [branch]) => {
            let branch = text(branch, "a branch")?;
            said(move |repo| repo.checkout(&branch))
        }
        ("extend", []) => said(|repo| repo.extend()),
        ("create-branch", [name]) => {
            let name = text(name, "a name")?;
            said(move |repo| repo.create_branch(&name))
        }
        ("create-branch", [name, start]) => {
            let described = "a name, and where it starts";
            let (name, start) = (text(name, described)?, text(start, described)?);
            said(move |repo| repo.create_branch_at(&name, Some(&start)))
        }
        ("delete-branch", [name]) => {
            let name = text(name, "a name")?;
            said(move |repo| repo.delete_branch(&name, false))
        }
        ("track", [name]) => {
            let name = text(name, "a branch of a remote")?;
            said(move |repo| repo.track(&name))
        }
        ("delete-remote-branch", [name]) => {
            let name = text(name, "a branch of a remote")?;
            said(move |repo| repo.delete_remote_branch(&name))
        }
        ("create-tag", [name, start, message]) => {
            let described = "a name, where it is or nil, and a message or nil";
            let name = text(name, described)?;
            let optional = |value: &Value| match value {
                Value::Nil => Ok(None),
                value => text(value, described).map(Some),
            };
            let (start, message) = (optional(start)?, optional(message)?);
            said(move |repo| repo.create_tag(&name, start.as_deref(), message.as_deref()))
        }
        ("delete-tag", [name]) => {
            let name = text(name, "a name")?;
            said(move |repo| repo.delete_tag(&name))
        }
        ("push-tag", [name]) => {
            let name = text(name, "a name")?;
            said(move |repo| repo.push_tag(&name))
        }
        ("fetch", []) => said(|repo| repo.fetch()),
        ("pull", []) => said(|repo| repo.pull()),
        ("push", []) => said(|repo| repo.push()),
        ("stash", []) => said(|repo| repo.stash_push(None)),
        ("stash-apply", [stash]) => {
            let stash = index(stash, "which stash")?;
            said(move |repo| repo.stash_apply(stash))
        }
        ("stash-pop", [stash]) => {
            let stash = index(stash, "which stash")?;
            said(move |repo| repo.stash_pop(stash))
        }
        ("stash-drop", [stash]) => {
            let stash = index(stash, "which stash")?;
            said(move |repo| repo.stash_drop(stash))
        }

        ("cherry-pick", [revision]) => {
            let revision = text(revision, "a revision")?;
            said(move |repo| repo.cherry_pick(&revision))
        }
        ("revert", [revision]) => {
            let revision = text(revision, "a revision")?;
            said(move |repo| repo.revert(&revision))
        }
        ("reset", [revision, keep]) => {
            let described = "a revision, and 'soft, 'mixed or 'hard";
            let revision = text(revision, described)?;
            let keep = match word(keep).as_deref() {
                Some("soft") => Reset::Soft,
                Some("mixed") => Reset::Mixed,
                Some("hard") => Reset::Hard,
                _ => return Err(expects(described)),
            };
            said(move |repo| repo.reset(&revision, keep))
        }
        ("merge", [revision]) => {
            let revision = text(revision, "a revision")?;
            said(move |repo| repo.merge(&revision))
        }
        ("rebase", [onto]) => {
            let onto = text(onto, "a revision")?;
            said(move |repo| repo.rebase(&onto))
        }
        ("rebase-interactive", [from, todo]) => {
            let described = "the first commit to do again, and the list of what to do";
            let (from, todo) = (text(from, described)?, text(todo, described)?);
            said(move |repo| repo.rebase_interactive(&from, &todo))
        }
        ("continue", []) => said(|repo| repo.proceed()),
        ("abort", []) => said(|repo| repo.abort()),
        ("skip", []) => said(|repo| repo.skip()),
        _ => {
            return Err(failed(format!(
                "git: {what} with {} argument(s) is nothing it can be asked",
                params.len()
            )));
        }
    })
}
