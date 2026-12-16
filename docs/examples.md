English | [繁體中文](examples.zh-TW.md)

# The example programs

## The example panels

An editor with no init file is the editor alone, without even its keys.
The directory editor, the file tree, the picker, the git tab and the list of keys that can
come next are programs in [`examples/`](../examples), each a plugin, and
an init file uses the ones it wants:

```lisp
; ~/.config/med/init.mlisp
(use "med:init")   ; all of them, keys too, or one by one:
(use "med:vim")
(use "med:keys")
(use "med:oil")
```

`med:oil` is `examples/oil.mlisp` at the tag of the med that runs it;
`:plugin.install` installs it (see [Plugins](plugins.md)), and
`:plugin.eject oil` copies it beside `init.mlisp`, to be changed there.
Each is a module: what it lets be set is set by the module's name, after
its `use`, as `(set! oil/oil-delete-forever true)`. Each brings its
commands and its keys:

| File | Key | Action |
| --- | --- | --- |
| `vim.mlisp` | | vim's keys, in every mode: see [Keys](keys.md#keys) |
| `keys.mlisp` | | the language server's, the tabs', flash's, the `space` leader keys and the `⌘` shortcuts |
| `oil.mlisp` | `space -` | the file's directory as a buffer to edit, as oil.nvim |
| | `space e` / `⌘⇧E` | the same, or from a listing back to the file |
| | `enter` / `-` / `_` | in a listing: open the line's file or directory / go up / the project's root |
| | `:w` | in a listing: do what the edits ask, after a popup says what (`y` / `n`) |
| `picker.mlisp` | `space f` / `⌘P` | find file |
| | `space /` / `⌘⇧F` | search in project |
| | `space S` / `⌘T` | find a symbol of the project, as the language servers running know them |
| | `space p` / `⌘⌥O` | open a project opened before, in a window of its own |
| | `space :` / `⌘⇧P` | every command, with what it does, its name on the command line and its keys, to run one |
| | `space ,` | the tabs of the window, the one used last first, to go to one |
| | `space '` | the picker again, as it was when it was put away |
| | `space x` | the places of the list that `]q` goes through, to choose one |
| | `space X` | what the language servers say of every file, as that list, the errors first |
| | `ctrl-q` | in the picker: make the rows on show that list, and go to the selected row |
| `structural.mlisp` | `space R` / `⌘⇧R` | find code by its shape, and replace it (below) |
| `git.mlisp` | `space g` / `⌘⇧G` | the repository as a tab of text (below) |
| | `space b` | who last changed each line of the file, in a tab |
| | `space h p`, `space h s`, `space h r` | the change from HEAD at the cursor: shows it, stages it, puts it back as it was (below) |
| `plugins.mlisp` | `space P` | the plugins: those used, to update and turn off, and those found on GitHub (see [Plugins](plugins.md#the-plugins-screen)) |
| `which-key.mlisp` | | the keys that can come next, after a pause |
| | `g ?` | in an oil listing: all of its keys at once (as `init.mlisp` sets it up) |
| `todo.mlisp` | `]T` / `[T` | a sign beside lines that say TODO, FIXME or NOTE, and from one to the next |
| `tree.mlisp` | `space e` / `⌘⇧E` | not loaded by `init.mlisp`: open and focus the file tree, or from it put it away (`j k h l`, `enter`, `R` refresh, `q` put away) |
| | `⌘B` | show/hide file tree (hidden at start) |
| `dired.mlisp` | `space -` | not loaded by `init.mlisp`: the file's directory, as Emacs's dired |
| | `space d` | the directory at a path typed in: whole, from `~`, or from the listing's or the file's directory |
| | `enter` / `-` | in a listing: open the line's file or directory / go up |
| | `i` | in a listing: edit the names, as wdired |
| `images.mlisp` | `space i` | not loaded by `init.mlisp`: the project's pictures in a sidebar (`j k`, `enter` opens one in a tab, `v` in a pane to the right, `R` refresh, `q` put away) |
| | `+` `-` / `0` / `1` | in a picture's tab: zoom / fit to the tab / as large as it is; `h` `j` `k` `l`, the arrows, the trackpad or a drag move a zoomed picture; `t` opens the file as text, `q` closes; `:e` of a picture opens it there too |
| `statusline.mlisp` | | the status bar, as a layout to change: the one the window draws without it |
| `titlebar.mlisp` | | the title bar: what is being edited, the project's directory (a click switches project) and its branch |
| | click the branch | switch branch (also `:titlebar.branches`): in the picker if it is loaded, or else in a popup |
| `auto-save.mlisp` | | not loaded by `init.mlisp`: saves the files with changes on leaving the window, as they are, not formatted; `:auto-save.toggle` turns it off and on |
| `make.mlisp` | `:make` | not loaded by `init.mlisp`: builds the project, and makes the places the build names the list that `]q` goes through; `:make.output` shows all the build said (below) |

With `which-key.mlisp`, a command that is half typed (`g`, `space`, `d g`)
lists what can follow at the bottom of the window once nothing has been
typed for 300 ms (`which-key-delay`), in an editor and in a panel alike,
and escape gives up on the command. A key that only starts longer
bindings is listed by how many they are, or by a name: `(which-key/which-key-name
"<Space>g" "git")`. It sets `key-timeout` to `nil`: `space` no longer
moves right by itself after a second, but waits for the next key.
`(which-key/which-key-help-key 'tree "?")` makes `?` in a table of keys list
all of them straight away, and the key typed then does what it does
there; `init.mlisp` does so with `g ?` for oil's listings, after their
keys are bound, as a key bound later is not on the list.

With `picker.mlisp`, `gr` lists the references to choose from, `space s`
the symbols of the file, `space c i` and `space c o` the callers and
calls of a function, and `gd`, `gy` and `gi` the places they find when
there are several; without it, each goes to the first. The references,
and the other places that are kept as a list (see
[Keys](keys.md#keys)), are that list in the picker: after one is
chosen, `]q` goes on from it. `space x` shows the places of the list
again, with the place gone to last selected. `space X` makes the list
the diagnostics of every file, the errors first. `ctrl-q` in the picker
makes the rows on show the list, and goes to the selected row; each row
must be a place, as the lines that `space /` finds are.

What is typed in the picker narrows the rows. A row stays if it has the
letters typed, in that order, in its name or in the grey text after it,
and the rows that fit best come first; but the rows with what is typed,
as it is, in the name come before the others. Each word typed must be
found. A capital letter typed must be a capital letter in the row; a
small letter fits both. `space /` and `space S` do not narrow by
letters: they ask the
search, or the language servers, again each time what is typed changes.
Before anything is typed, `space f` lists the files of the other tabs
first, the one used last at the top.

`space :` (`⌘⇧P`) lists every command but the vim engine's own, which
`:help` lists. A row has the command's name, what the command says of
itself, the shortest name the command line knows it by, and its keys.
The letters typed are looked for in the name and in what the command
says of itself. `enter` runs the command. A command whose argument the
command line completes, as the file of `:e`, is put on the command line
instead, for the argument to be typed.

`space ,` lists every tab of the window, in every pane. The tab used
before this one is first and the tab being edited is last, so `enter`
at once does what `ctrl-^` does, and across panes. A tab with changes
that are not written has `●` before its name.

`space '` opens the picker as it was when it was put away: what it
picked from, the text typed and the row selected. Each project has its
own. The files, the commands and the tabs are read again; what a search
found is shown as it was, and looked for again once something is typed.
The list of projects is never gone back to.

With `titlebar.mlisp` loaded as well, the branches are in the picker
(`:titlebar.branches`, `:picker.branches`, or a click on the branch):
the branch committed to last is first, and the branch checked out is
last, after `●`.

What the picker picks from is called a source here: the files, the
commands and the tabs are each a source. A program adds its own with
`picker-source`:

```lisp
(import picker :only (picker-source))

(picker-source 'notes
  :description "Open one of my notes"
  :placeholder "Open note…"
  :load (fn (give)
          (give (map (fn (entry)
                       (list :label (get entry :name) :detail "notes"
                             :path (get entry :path)))
                     (list-dir (path-join (project-root) "notes"))))))
```

This makes the command `picker.notes`, to bind a key to. A row is
`(:label :detail ...)`: the name, and the grey text after it. A source
can put other values in a row, and `:confirm` gets the row with them. A
source with the name of another takes its place.

| Option | Is |
| --- | --- |
| `:load` | `(fn (give) ...)`, called when the picker opens. It calls `(give rows)`, at once or later, with every row there is, and the picker narrows them by what is typed. `(give rows true)` gives rows to show while the rest are still looked for. A row with `:selected` true is the row selected until something is typed |
| `:search` | `(fn (query give) ...)`, called each time what is typed changes: it gives the rows for that text. A source has `:load` or `:search`, and not both |
| `:min-query` | how many characters must be typed before `:search` is called (0) |
| `:match` | `(fn (query given limit) ...)`, for a source that makes the rows from what `:load` gave itself. `:load` can then give something that is not rows: the files give paths, and only the best are made into rows |
| `:confirm` | `(fn (row) ...)`: what `enter` on a row does, after the picker is put away. Without it, a row with `:index` goes to that place of the list of places, a row with `:project` opens that project, and a row with `:path` opens that file at its `:line` and `:col` |
| `:description` | what the command `picker.<name>` says of itself |
| `:placeholder` | the text in the input while it is empty |
| `:order` | `'place-first` puts the grey text before the name, as the search has it |
| `:keep` | `false` for a source that `space '` does not go back to |

Rows given after the picker was put away, or after it opened on another
source, are dropped. The module exports these too:

| Name | Is |
| --- | --- |
| `(picker-open name)` | opens the picker on a source, as `picker.<name>` does |
| `(picker-close)` | puts the picker away |
| `(picker-item)` | the row selected |
| `(picker-items)` | the rows on show |
| `(picker-query)` | the text typed |
| `(picker-source-name)` | the name of the source the picker is on |
| `picker-limit` | the most rows the picker shows after it narrows them (500) |

A source's own key is bound in the picker's table, and its command looks
at `(picker-source-name)`, as the key is there for every source:

```lisp
(defcommand "user.note-delete" "Delete the note selected"
  (fn ()
    (when (= (picker/picker-source-name) 'notes)
      (delete-file (get (picker/picker-item) :path)))))
(bind 'picker "<C-d>" "user.note-delete")
```

On macOS the picker's input takes `ctrl-a` and `ctrl-e` itself, to go
to the start and the end of the text, so a key of a source must be
another one.

With `make.mlisp`, `:make` runs `make/command` (`"make"` at the start)
with `sh`, in the project's directory and its environment. `:make cargo
clippy` runs that command this one time. Nothing is shown while the
build runs. After the build, each line of the output that names a file
of the project and a line number is a place: `path:line` or
`path:line:col`, as gcc, clang, go and rustc write them, and
`path(line,col)`, as tsc does. The places are the list `errors`, and
the cursor goes to the first one. After the next build, the cursor
stays on the place it was on if the build still names it.
`:make.output` shows all the output in a tab. `make/patterns` is the
list of regular expressions that find a place in a line: add one for a
tool that writes places in another way. To set the command:

```lisp
(use "med:make" :config (fn () (set! make/command "cargo build")))
```

With `structural.mlisp`, `space R` puts up a popup for structural search
and replace in the language of the file being edited, as IntelliJ IDEA
has it, with what is selected as the pattern if anything is. A pattern
is code with `$name$` where anything may be (see [Code by its
shape](lisp.md#code-by-its-shape)); what is wrong with it is said as it
is typed. `tab` goes between the pattern and the replacement, and each
match shows what it would be made. `ctrl-n` and `ctrl-p` move, `ctrl-t`
checks or unchecks a match, `ctrl-u` all of them, `ctrl-r` makes the
checked ones their replacement, and `enter` goes to the match. A match
with a comment that would be lost is shown, and left as it is.

With `oil.mlisp` (as oil.nvim), a directory is a tab called
`oil:///the/directory/` with a name to a line, a directory's with `/`
after it, the names that start with a dot left out until `g .`. It is
text to edit with vim's keys like any other, and `:w` does to the disk
what the edits ask for, once a popup has listed it all and `y` has said
yes: a name changed moves its file (with a `/` in it, into a directory
below or above, made if need be), a line taken out puts its file in the
trash (or with `(set! oil/oil-delete-forever true)` does away with it), and
a line put in makes an empty file, or a directory if it ends in `/`.
Each line is known to be the file it was put up as while it is edited,
as oil.nvim knows it by a number hidden on the line: a line cut with
`dd` and put with `p` in another listing moves its file there, `yy` and
`p` copy it, and a `:w` writes every listing with changes at once.
Nothing is done unless all of it can be: no two lines may say the same
name, nor one a name that is there already, unless that file is taken
out in the same write. `C-l` reads the disk again (asking first if
there are changes), `g x` opens the file with the system's program for
it, and `C-c` closes the listing, back to the file it was opened from.
Going to a file or a directory closes the listing it is gone from,
unless it has changes not written. Oil.nvim's own key for it is `-`,
which `vim.mlisp` gives to a motion: `(bind 'normal "-" "oil.open")` has
it the oil way.

`tree.mlisp`, `dired.mlisp` and `images.mlisp` are not loaded by
`init.mlisp`; a `(load ...)` of one after it has it.

With `dired.mlisp` (as Emacs's dired), a directory is a tab of names, one
to a line, a directory's with `/` after it, what git ignores among them,
and after each name what `ls -l` says of it. The keys are dired's, in the
table `dired`, and vim's motions stay; what is not edited stays as it is
put up. `m` marks a file and `d` flags it for deletion, `u` and `U` take
marks off, `t` turns them around, and `* *`, `* /`, `* @`, `* .`, `% m`,
`% d`, `~` and `#` mark or flag by kind, by extension or by a regular
expression. On the marked files, or else the one on the line, `C` copies,
`R` renames or moves, `S` and `H` link, `% C` and `% R` copy and rename by
a regular expression, `D` deletes (`x` the flagged), `M` and `O` change
the mode and the owner, `T` touches, `Z` compresses and uncompresses, `!`
runs a shell command (`*` alone in it for all the files, `?` for each),
and `=` diffs; `+` makes a directory, and `c` an empty file. What asks for a name, or for a y,
asks in a popup. `s` lists newest first, `(` hides the details, `g r`
reads the disk again, `q` closes the listing. With `(set!
dired/dired-dwim-target true)`, as in Emacs, `C`, `R`, `S` and `H` offer the
directory of the listing in the next pane, so that two listings side by
side copy and move between them; every listing up reads the disk again
after. A listing is in one pane: in a new one (`ctrl-w v`), `space -`
lists the project's root, taking it from the pane that had it, and
`enter` goes down from there; `space -` back in a file's pane lists its
directory. Going down and up from a listing lists the other directory in
the same tab, so that there are not a tab of each; not while names are
being edited and not yet written, nor when that directory has a tab
already. A file opens in a tab of its own. `(set! dired/dired-reuse-tab false)`
gives each directory a tab of its own again.

`i` (or `C-x C-q`) edits the names, as wdired. Change a name and `:w`
(or `C-x C-s`) renames the file; a name with `/` in it moves it, into
directories that are made if need be. An empty line puts its file in the
trash, which takes `:w!`. Nothing is done unless all of it can be: the
lines must stay as many as the files, and a new name may not be one that
is there already, another line's included, so two files trade names in
two writes. `C-c C-k` gives the changes up. There are no subdirectories
inserted into a listing, and no searching or replacing in the files.

Git, with `git.mlisp`, is a tab of text: what git stopped in the middle
of, the files with conflicts, the changed files as a tree of their
folders, the stashes, the branches, those of the remotes, the tags and the
commits. The motions, the search and
`y` are vim's, and each other key does one thing to what the cursor is
on. The text is git's own: it is read again after each thing done, and
when the files change on disk.

| Key | Does |
| --- | --- |
| `tab`, `za` | shows the file's diff under it, or hides it; closes a folder, or opens it; on a heading, what is under it |
| `-` | checks the box of the file, the folder or the hunk: stages what is not staged of it, or, all of it staged, unstages it; on the heading, everything |
| `s`, `u` | stages, unstages: the file, the folder, or in its diff the hunk the cursor is in; on the heading, everything |
| `S`, `U` | stages everything (but the files with conflicts), unstages everything |
| `x` | discards the change (of a file or a folder, every change, staged or not; of a hunk or lines, what is not staged), deletes the branch or the tag, drops the stash: after asking |
| `enter`, `o` | merges a file with conflicts in three panes; opens the file, at the line of the diff; checks the branch out; shows the commit's changes, or the stash's or the tag's, in a tab (`q` closes it, `enter` opens the file at the line) |
| `a`, `A` | brings it here: cherry-picks the commit, merges the branch or the tag (after asking), applies the stash; `A` applies the stash and drops it |
| `O`, `T` | settles a file with conflicts as our side has it, or theirs; `s` says they are seen to |
| `cc`, `ca`, `ce` | commits what is staged, with the message in the pane below (opening it first); switches between amending the last commit and a commit anew; puts what is staged into the last commit, its message kept |
| `cb`, `cs` | a new branch, at the commit or branch on the line; stashes every change |
| `ct` | a new tag, for the commit, branch or tag on the line, or for the last commit: its name, and after a space a message, for a tag with a message of its own |
| `ri`, `ro` | does the commits again from the one on the line, by a list; rebases onto the branch or commit on the line (after asking) |
| `rv`, `rs` `rm` `rh` | reverts the commit; resets to it, soft, mixed or hard (which asks first) |
| `rc`, `ra`, `rk` | when git stopped in the middle (a rebase, a merge, a cherry-pick, a revert): goes on, gives up (after asking), skips |
| `p`, `P`, `f` | pull, push, fetch; on a tag, `P` sends that tag |
| `]h`, `[h` | goes to the next hunk of a diff, or the one before |
| `Fa`, `Fp`, `Ft`, `Fb`, `Fc` | lists only the commits by an author, that change a file or a folder, with some words in the message, of one branch; all of them again |
| `g r`, `q`, `g ?` | reads the repository again; closes the tab, the pane at its right and the message pane; lists these keys, with `which-key.mlisp` |

Under Changes, the files are a tree of their folders; a folder with
nothing but one folder in it is named as one with it (`src/git/`). Each
file, folder and hunk has a box: `[x]` when all of it is staged, `[ ]`
when none of it is, `[-]` when some is. A file's diff is of every change
from HEAD to the file on disk, staged or not, so a change stays in it
once staged, its hunk's box checked. A change staged and then put back
on disk has nothing to show, and the diff says so.

To stage only some lines of a diff, select them first: `V`, `j`, `s`
stages those lines and no others, and `u` and `x` go by a selection the
same way. A selection that has a file's own line is the whole file.

Under Commits are those of every branch, remote branch and tag, and of
HEAD, the newest first, each after its row of the graph: `●` is the
commit and the lines are its branches, each in a color of its own
(`git/git-lane-colors`), joined where one was made from another (`╯`)
or merged into it (`╮`). The first `git/git-log-limit` (100) are read,
and the next as many once the cursor is on the last; past
`git/git-log-most` (1000) the first ones go, and the heading says which
are listed (`Commits (101–1100)`). `F` lists only some: `Fa` those by
an author, `Fp` those that change a file or a folder, `Ft` those with
some words in the message, `Fb` those of one branch, each asked for in
a popup with the one on the line written already; `Fc` lists them all
again. The heading says how they are filtered (`Commits (12, author:
Ada)`). By an author or by words, the commits listed are mostly not
each other's parents, so there are no lines between them. `ri` goes by
the branch the repository is on, whatever is listed.

A pane at the right of the tab shows what the cursor is on: a file's
diff; a commit's message and the files it changed, as a tree of their
folders (a merge's from the branch it was made on), and so for the
commit a branch or a tag is at, where `enter` on a file shows what the
commit changed in it, in a tab; or a stash's changes. It follows the cursor once the cursor stays a moment, and
in a diff on show in the tab it goes to the cursor's hunk. It is text
with keys of its own: `s`, `u` and `x` there act on its lines as in the
tab, the file's name standing for the whole file; `enter` opens the
file at the line; `q` closes the pane. Closing the tab closes it too.
`(set! git/git-side false)` leaves it out, and `git/git-side-delay` is
how long the cursor stays before it follows (60 ms).

A diff with room for it is side by side, there, in the tab and in the
tab of a commit's changes: the file as it was at the left and as it is
at the right, each line with its number, beside the line it became. A
line taken out or put in has nothing beside it. The code is in the
colors of its syntax, over red where it was taken out and green where
it was put in, the words a change took brighter. `s`, `u` and `x` go by
rows: with a row selected, they act on what is on it, both sides. A
diff narrower than `git/git-split-width` cells (100) is as git writes
it. `]h` and `[h` go from hunk to hunk.

`cc` opens a pane below for the message, as text: as many lines as it
takes, and `:w` commits what is staged; so does `cc` in the tab once a
message is written. The pane stays, empty again, for the next commit,
until `:q` closes it, or `q` closes the tab; that keeps a message not
yet committed for the next time, and so does one git would not take.
Its first line says whether `:w` amends the last commit instead: `ca`
switches that, and puts the last commit's message in if there is none
yet. Lines that start with `#` are left out. `ri` opens the list of
commits as text, the first done first, one to a
line with `pick` before it: put the lines in another order, take one
away to drop its commit, or change the word to `edit` (git stops
there: `ca` changes the commit, `rc` goes on), `squash` or `fixup`
(the commit goes into the one above), and `:w` does it.

Under Remotes are the branches of the remotes, as the last fetch left
them. One is a branch for `a`, `ro`, `cb` and the resets; `enter` goes
to the branch here that follows it, made first if there is none, and
`x` deletes it on the remote itself, after asking. `x` on a tag deletes
it here: a remote that has it keeps it. Remotes and Tags have nothing
shown under them until `tab` on the heading opens them;
`git/git-folded` is the list of the headings that start so, `'(remotes
tags)`.

`space b` in a file puts who last changed each of its lines in a tab:
before each line the commit it is from and the day, and after the first
line of each run of one commit's, the author and what the commit says.
There `enter` shows the commit of the line, `o` opens the file at the
line and `q` closes the tab. `~` blames the file again as it was before
the line's commit, by the name it had then: who wrote what the line
took the place of. In the tab of the repository, `space b` is for the
file on the line. The lines are those written to disk, not what is
being edited.

`enter` on a file with conflicts merges it in three panes: our side's
file at the left, over the tab, the file itself in the middle and their
side's at the right, each side at the lines beside the middle's cursor,
the conflict the cursor is in brighter. The middle is the file, edited
as any other, its conflicts over green (ours) and red (theirs). There
`]n` and `[n` go to the next conflict and the one before, and `co`, `ct`
and `cb` put the one the cursor is in as our side has it, as theirs
has it, or both, ours first; in that file they take the place of vim's
`ct` and `cb`, and `u` undoes them. Once no conflict is left, `:w` asks
whether to mark the file resolved (`git add`): `y` does, and the sides
and the file close: the tab is back, with the keys and its pane at the
right. A side closed (`:q`), another file up in the middle, or the file
settled some other way (`O`, `T`, `s`, `ra`, a terminal) puts the merge
away too. `q` on a side puts the sides away. `git/git-merge-delay` is how
long typing stops before the sides follow (150 ms). Where one side
deleted the file, or it is not text, `enter` opens it and says what `O`
and `T` would do.

In a file, with the `git-gutter` option (on unless turned off), the marks beside the numbers
show what is not as at HEAD, and `]h` and `[h` go from one change to the
next. `space h p` shows the change at the cursor in a popup, what it was
and what it is, as does a click on its mark; there `s` stages it, `r`
puts it back and `esc` closes it. `space h s` stages it: what the file
on disk has of it, so a file with changes not written is written first,
after asking. `space h r` puts its lines back as they are at HEAD, in the
file being edited and not on disk: `u` undoes that.

What git says of the last thing done is under the branch at the top,
until the next: a failed push, or which files conflict. The keys are
after each heading; `(set! git/git-hints false)` leaves them out.
`git/git-diff-limit` is how many lines of one file's diff are shown
(2000).
