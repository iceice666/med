English | [繁體中文](keys.zh-TW.md)

# Keys and commands

## Keys

med binds no key by itself: with no init file, no key does anything
but `:`, which opens the command line for as long as nothing at all is
bound in normal mode. A popup over the editor says so, and what to type;
it steps aside while the command line is open, escape or a click beside
it puts it away, and it goes once keys are bound. There,
`:install_default_config` writes an `init.mlisp` to the configuration
directory that uses the programs of [`examples/`](../examples), each a
`med:` plugin, and the theme of `examples/themes/`; it runs it, and lists
the plugins for `:plugin.install!` to install them from GitHub, at the tag
of the version that is running (`v0.2.5` for 0.2.5). It needs the network,
`curl` and `git`. It leaves files that are there already alone and says
which, and `:install_default_config!` overwrites them. Given a ref, it
uses the examples of that ref instead: `:install_default_config main` for
the latest.

The keys below are the ones of [`examples/vim.mlisp`](../examples/vim.mlisp)
(vim's) and [`examples/keys.mlisp`](../examples/keys.mlisp) (the rest), which
an init file uses, in that order:

```lisp
; ~/.config/med/init.mlisp
(use "med:vim")
(use "med:keys")
```

Editing is vim: modes (`v`, `V` and the block of `ctrl-v`, with `I`, `A`
and `c` on every line of it), counts, operators (`d c y > < gu gU g~ gc =
! gq gw`),
motions, text objects (`iw i" i( i{ ip` …), registers, marks (`ma`, `'a`,
`` `a ``, `''`), macros (`qa` … `q`, `@a`, `@@`), `.`, `/ ? n N * #`, `:s`,
`:w :q :wq :e :bn :bp :bd :wa :qa :mks :project :vs :sp :close :only`. The unnamed register is the system
clipboard. Searches go as vim's with `ignorecase` and `smartcase`: a
pattern with no capital letter matches any case, one with a capital only
its own, and `\c` / `\C` in it say which; `*` and `#` match the word in
any case.

More of vim's keys:

| Key | Action |
| --- | --- |
| `R` | replace mode: each character typed takes the place of the one under the cursor, and past the end of the line it is added. Backspace puts back what was there. `3Rab` and escape writes `ab` three times. The keys are those of the `insert` table, the cursor is a line under the character, and `(mode)` is `'replace` |
| `ctrl-a` / `ctrl-x` | add 1, or the count, to the number at or after the cursor on its line / take it off. Decimal numbers (a `-` before one is its sign, but not after a letter or a digit: `foo-1` becomes `foo-2`), `0x1f` and `0b101`; `007` stays three digits wide. On a selection, the first number of each line of it |
| `g ctrl-a` / `g ctrl-x` (visual) | the same, but 1 for the first line, 2 for the second, and so on: a column of `0` becomes `1`, `2`, `3` |
| `gn` / `gN` | select the next / previous match of the last search, or the one the cursor is in. After an operator it is what the operator acts on: `cgn`, the new text and escape, then `.` for each match after it |
| `&` / `g&` | the last `:s` again on the cursor's line, with no flags / on every line, with the same flags |
| `g_` | the last character of the line that is not a blank |
| `[(` `[{` / `])` `]}` | back / on to the bracket around the cursor that has no other of its pair between |
| `g;` / `g,` | to where an older / newer change was made. Up to 100 are kept, one for a line |
| `ZZ` / `ZQ` | `:x` / `:q!` |
| `=` | an operator: the language server formats the lines it is given (`=ip`, `==` for the line), as `space =` does a selection |
| `!` | an operator: opens the command line with the lines it is given as the range and `!` after it, for a command to give them to: `!ip`, then `sort` and enter. `!!` is the line |
| `gq` / `gw` | operators: break the lines again so that none is wider than `text-width`, below. `gqq` and `gww` are the line. After `gq` the cursor is on the last of the lines; after `gw` it stays on its text |
| `ctrl-r` (insert, replace, `:`) | then the name of a register: its text is typed. On `:` it is the first line of it, and `ctrl-r ctrl-w` is the word under the cursor |
| `ctrl-o` (insert, replace) | one command of normal mode, with its count and motion, then back |
| `ctrl-v` (insert, replace) | the next key as it is: `tab` is a tab character whatever the file is indented with, and a bracket does not close |

Text deleted or changed goes to the numbered registers as in vim: whole
lines, text with a line break in it, and what `%`, `{`, `}`, `n`, `N` or
a motion to a mark went over go to `"1`, and what was in `"1` to `"8`
moves one on. Less than a line goes to `"-`. With a register named
(`"ad`), only that one is written. Four can only be read: `".` is the
text typed last in insert mode, `":` the last command line, `"/` the last
search, and `"%` the file's path from the project's root. `:reg`
(`:registers`, `:di`, `:display`) lists the registers that have text, in
the tab `registers`; `:reg a b` lists those two.

Besides the marks `m` sets, `'[` and `']` are the start and the end of
the last change or yank, `'<` and `'>` the two ends of the last
selection, `'.` where the last change was made, and `'^` where insert
mode was left last. `mode.insert_last`, vim's `gi`, goes there and
inserts. It has no key here, `gi` being the implementations', so it needs
one of its own: `(bind 'normal "gI" "mode.insert_last")`.

The command line has these of vim's as well. A range goes before the
name: line numbers, `.`, `$`, `%`, a mark (`'a`), `+2`, and `'<,'>`, the
selection, which `:` in visual mode writes. Where there is none, it is
what is in brackets.

| Command | Does |
| --- | --- |
| `:g/pat/cmd`, `:g!/pat/cmd`, `:v/pat/cmd` (the file) | runs `cmd`, which is anything the command line takes, on each line that has a match of `pat`; `:g!` and `:v` on each that has none. One step to undo: `:g/TODO/d`, `:v/x/norm A;` |
| `:norm keys` (the cursor's line) | types the keys in normal mode, at the start of each line. The keys are written as for `bind`: `:%norm Aend<Esc>`. `:normal` is the same |
| `:m addr` (the cursor's line) | moves the lines to below the line `addr`; `:m 0` to the top |
| `:t addr`, `:co addr` (the cursor's line) | copies them there |
| `:j`, `:j!` (the cursor's line and the next) | makes the lines one; with `!`, no blank between |
| `:pu x`, `:pu! x` (the cursor's line) | puts register `x` in as lines of its own, below the line; with `!`, above it |
| `:sort` (the file) | sorts the lines. `:sort!` the other way; after it, `i` for any case, `n` by the first number in each line, `u` to keep one of lines that are the same, `/pat/` to sort by what is after the match, and `r` with it by the match itself |
| `:d x`, `:y x` | delete, yank into register `x` |
| `:k x`, `:mark x` | set mark `x` on the line |
| `:&`, `:&&` | the last `:s` again; `&&` with its flags |
| `:format` | with a range, the language server formats those lines: `:2,4format` |
| `:!cmd` | with a range, gives the lines to `cmd` to read and puts what it prints in their place, as one step to undo: `:%!sort`. If the command fails the text stays as it is, and the status bar has the first line of what the command said was wrong |
| `:r file`, `:r !cmd` (the cursor's line) | puts the file's text, or what `cmd` prints, below the line: `:r !date` |

Not as in vim: a name is `:norm` or `:normal` but not `:norma`. `:g` and
`:norm` go to the lines they were given at first, wherever those are by
then, so `:%norm dd` deletes every line, and a line that one of them adds
is not gone to. `.` does not do a command line again.

`:w` writes the file whole or not at all (but for a file with more than
one name, a hard link, and one in a folder med cannot make files in,
which are written in place), and not over a change made on disk since
med read it: then it says so, `:w!` writes all the same, and
`:e!` reads the file again, dropping the changes here (`u` gives them
back). A tab with no changes takes a change on disk when the window comes
to the front; one with changes keeps them and says, once, that the file
changed.

Unsaved changes are kept on disk, a second after they are made and at
most 15 seconds into a long run of typing, under `recovery/` in med's
state directory. They go once the file has none left: saved, undone back
to the file, or closed with `!`. So if med stops without saving them, by
a crash, a kill or the power going off, opening the file again puts them
back, as one change that `u` takes back, if the file is still the one
they were made to. If it has changed since, the status line says so:
`:recover` puts them in all the same, and `:recover!` drops them. Changes
that another med, still running, keeps are left to it. On opening a
project, med says how many of its files that are not open have changes
kept; `:workspace.recover_list` lists them (with `picker.mlisp`, to
choose one) or opens the first. What is kept over 30 days is dropped.
`(set-option 'recovery false)` keeps nothing; `recovery-delay` is the
wait in milliseconds (1000), `recovery-max-size` the largest file kept,
in bytes (32 MiB), and `MED_NO_RECOVERY` turns it off for a run. Tabs of
no file are not kept. To save the files on leaving the window, there is
the example `auto-save.mlisp`.

| Key | Action |
| --- | --- |
| `gd` / `gr` / `K` | definition / references / hover |
| `gD` / `gy` / `gi` | declaration / type definition / implementations |
| `space s` | the symbols of the file, to go to one |
| `space c i` / `space c o` | what calls the function under the cursor / what it calls |
| `space c u` / `space c d` | what the type under the cursor is made from / what is made from it |
| `gx` | go where the text under the cursor leads, as the server sees it: the file it names is opened, an address in the browser |
| `+` / `_` (visual) | select the next part around the selection, as the server sees the text: a name, the call it is in, the statement, the function / go back to what was selected before |
| `space l` | the lenses of the file (run a test, its references…), to run one |
| `space c m` | rust-analyzer: what the macro under the cursor comes to, in a tab of its own |
| `space c p` | rust-analyzer: where the module of the cursor is declared |
| `space c r` | rust-analyzer: what can be run where the cursor is (a test, the tests of a module, the program), to run one in a terminal |
| `space c k` | rust-analyzer: open the page that tells of the name under the cursor, as on docs.rs |
| `space c s` | rust-analyzer: make code of one shape into code of another, by a rule typed after `:ssr`; on a selection, only in it |
| `space c h` | clangd: the header of a source file, or the source file of a header |
| `]d` / `[d` | next / previous diagnostic |
| `:editor.diagnostic_related` | the other places the diagnostic under the cursor is about, to go to one |
| `:editor.diagnostic_help` | open the page that tells of the diagnostic under the cursor |
| `]q` / `[q` | next / previous place of the list of places (below); a count goes that many places |
| `]Q` / `[Q` | last / first place of the list of places |
| `]h` / `[h` | next / previous change from HEAD that the gutter marks |
| `za` / `zo` / `zc` | toggle / open / close the fold on the cursor's line |
| `zR` / `zM` | open / close every fold |
| `space r` | rename: the name it has is put after `:rename`, to be changed there |
| `space a` | code actions, for the cursor or the selection: `j` `k`, `enter` or a number |
| `space .` | fix what is under the cursor, or selected: the fix its server prefers, or the only one there is, is made at once; otherwise the fixes are listed |
| `space =`, `:format` | format the file, or the selection where the server can format a part; `:2,4format` and the operator `=` format lines |
| `ctrl-s` (insert) | the signature of what is being called; it comes up by itself after `(` |
| `ctrl-n` `ctrl-p` `tab` | completion menu: next, previous, accept |
| `tab` / `shift-tab` (insert, in a snippet) | the next / previous place of a completion to fill in; what is typed at a placeholder takes its place |
| `tab` / `shift-tab` (on `:`) | complete a command's name, a file after `:e` `:w`, or a topic after `:h`; again for the next / previous match |
| `ctrl-o` / `ctrl-i` | jump back / forward |
| `gt` / `gT`, `⌘⇧]` / `⌘⇧[` | next / previous tab |
| `ctrl-^` (`ctrl-6`), `:b#` | back to the tab the pane showed before this one |
| `space ,` | with `picker.mlisp`: the tabs of the window, the one used last first, to go to one |
| `⌘N`, `:tabnew` / `:enew` | a new, empty tab, which the next file opened takes the place of; `:tabnew file` opens the file |
| `⌘⌥T`, `:tabonly` | close the other tabs of the pane; those with unsaved changes stay, unless it is `:tabonly!` |
| `ctrl-w v` / `ctrl-w s`, `:vs` / `:sp` | split the pane: a new one, with an empty tab, to the right / below |
| `ctrl-w h j k l`, `ctrl-w w` / `ctrl-w W` | the pane to the left, below, above, right; the next / previous one |
| `ctrl-w c` / `:close`, `ctrl-w o` / `:only` | close the pane / every other pane: their tabs go to the pane left with the keys |
| `ctrl-w H J K L` | move the tab to the pane to the left, below, above, right, the keys going with it; with no pane that way, to a new one split off there. A pane left with no tab closes. Unlike vim, which moves the whole window to the edge |
| `ctrl-w x`, `ctrl-w r` / `ctrl-w R` | exchange the pane with the next one in its row or column (the one before if it is the last); move every part of the row or column one place on / back. Each place keeps its size, and the keys stay with the pane |
| `ctrl-w +` / `ctrl-w -`, `ctrl-w >` / `ctrl-w <`, `ctrl-w =` | the pane taller / shorter, wider / narrower, by a twentieth of its split times the count (`3 ctrl-w >`), from the pane beside it; every pane as big as those beside it. A drag of the line between two panes moves it. Sizes are not kept in the session |
| `space w` / `⌘S`, `space q` / `⌘W` | save, close tab |
| `space m`, `:preview` | a Markdown file rendered, in a pane split off to the right that follows it as it is typed, the keys staying with the file; again, to the preview and back. Its images are drawn: paths are from the file's folder, `data:` URLs work, and images on the web are fetched with curl |
| `space t`, `:terminal` | a shell in the project's root and environment, in a pane split off below, or where the option `terminal-split` says: `(set-option 'terminal-split 'right)` beside, `nil` as a tab of the pane being edited; again, to it, if it is still running. `:terminal cmd` runs `cmd` in a new one, `:terminal!` starts another shell. In it every key goes to the program but ⌘ ones; the wheel and `shift-pageup` / `shift-pagedown` scroll back through what went by, a drag of the mouse selects (twice, words; three times, lines) and `⌘C` copies it. `ctrl-\ ctrl-n` is normal mode: what went by, copied into an editor, to move about, search, yank, and to go to another pane from; it is not kept up to date, and changes to it go nowhere. `i`, `a` or anything else that inserts goes back to the program. Once the program is done, a key closes the tab, and normal mode still reads what it wrote |
| `:!cmd` | runs `cmd` with the project's `$SHELL` in the project's root and environment, and shows what it prints, stdout and stderr in the order they came, and how it ended in the tab `shell output` of the pane being edited, once it is done. The tab says it is running until then, and the next `:!` writes over it. Nothing is read from the keys: for a program that asks for input, or to watch output as it comes, use `:terminal cmd` |

Surround, as in nvim-surround: `ys` and a motion or text object, then the
delimiter (`ysiw)`, `yss"` for the line), `ds"` to take one away, `cs"'`
to change it, and `S` on a selection. A closing bracket, or `b` `r` `B`
`a`, is the pair as it is; an opening one has a blank inside each.

To go to text on screen, as in flash.nvim: `s`, then some of the text.
Every place that has it is marked and gets a letter, the nearest ones the
letters easiest to type, and the rest of the text is dimmed. The letter
goes to its place, `enter` to the first place after the cursor; backspace
takes a character back and escape gives up, as does text that is nowhere
on screen. A letter that could be more of the text is never a label, and
small letters are capitals as well until a capital is typed. In visual
mode the selection goes there. After an operator the key is `z`, `s` being
surround's, and what is found goes with its first character: `dzfoa`. The
command is `motion.flash`; what `s` is in vim, `cl` still is.

The rest of flash.nvim goes by the same marks:

| Key | Action |
| --- | --- |
| `f` `F` `t` `T` | look on every line on screen, not only the cursor's. Where else they could go is marked, and while it is the key again goes on to the next, as `;` does, and `F` after `f` back, as `,` does; any other key is itself again |
| `S` | a label before and after each syntax node around the cursor, the smallest `a`. The label selects its node, `enter` the smallest; `]x` and `[x` go on from there. After an operator the node is what it acts on: `dSs` |
| `r` after an operator | `s` for the operator to go and work elsewhere: the text and its label, then a motion or text object there, and the cursor comes back to where it was. `yrfoaiw` yanks a word further down |

Those are `motion.flash_find_forward` and the three like it, `select.flash`
and `motion.flash_remote`. Vim's own `f` and `t`, which stay on their line,
are `motion.find_forward` and the like, and what `S` was, `cc` still is.

Brackets and quotes close as they are typed, the closing one is stepped
over, and backspace between the two takes both; `(set-option 'auto-pairs
false)` turns that off.

`Tab`, `>>` and a new line indent by what the file's language says (2 for
med-lisp, Markdown, TOML, Nix, JavaScript and the like, 4 for Rust or
Python), or by what the file is indented with already. `(set-option
'tab-width 4)` makes it 4 columns in every file; `nil` goes back. Files
indented with tabs keep them, that many columns wide.

`(set-option 'relative-number true)` numbers each line by how far it is
from the cursor's, the count `j` or `k` takes to get there, as vim's
`relativenumber` with `number`: the cursor's line keeps its own number.

The view keeps 3 lines between the cursor and its top and bottom, as
vim's `scrolloff`, and `H`, `L`, `ctrl-e` and `ctrl-y` keep to that
too, but at the start and end of the file. `(set-option 'scroll-off 5)`
makes it 5; 0 lets the cursor go to the edge, and 999 keeps it in the
middle.

The cursor's line is marked, as vim's `cursorline`, and `(set-option
'cursor-line false)` leaves it as the others. `(set-option 'color-column
80)` marks the 80th column down the view, as vim's `colorcolumn`; a list,
`'(80 120)`, marks each, and `nil` none, as at first.

`gq` and `gw` leave a line 80 cells wide at most, and `(set-option
'text-width 100)` makes it 100, as vim's `textwidth`. Nothing breaks a
line while it is typed. A paragraph is lines that start the same: with
the same indentation, the token of a line comment (`//`, `///`, `#`) and
the `>` of a quote, and each line it is broken into starts so too. A list
item (`- `, `* `, `1. `) is a paragraph of its own, and its other lines go
under its text. Empty lines, lines with no letter or digit in them
(`---`), headings, the rows of a table and what is between two lines of
`` ``` `` stay as they are. Chinese and Japanese text breaks between any
two characters, but not before `，` or `。` and the like, and a character
of it is two cells.

`(set-option 'wrap true)` goes on with a line longer than the view on
the next row of it, rather than off its right edge, as vim's `wrap`: at
any character, a wide one or a tab going on whole. Only the first row
has the line's number. The view scrolls by rows, `scroll-off` counts
them, and a click goes to the char under it on whatever row. `j` and `k`
still go a line at a time, and `gj` and `gk` (`motion.row_down`,
`motion.row_up`) a row, keeping to the same cell of it; where nothing
wraps they are `j` and `k`. What is said after a line's end, a
diagnostic or a program's text, is cut off at the right edge, and
`color-column` marks a column of the view, on every row. With
`set-buffer-option` and `buffer-language` it can be for some files only:
`(set-buffer-option 'wrap true)` where the language is `"markdown"`.

`(set-option 'indent-guides true)` draws a thin line down each step of
the lines' indents, a step being the file's tab width, as vim's
indent-blankline; a blank line has the indent of the lines around it,
so that a block's lines go on through it. The line of the block the
cursor is in is the stronger, down the block. A tab can have its own.

`(set-option 'whitespace true)` marks each space with a faint `·` and
each tab with a `→` in its first cell, as vim's `list`, so that the two
can be told apart. A no-break space (U+00A0, and the narrow U+202F) is
marked `␣`, and a full-width space (U+3000) `□`. The marks are drawn
under the text and take no room of their own; their color is the
theme's `whitespace`. A tab can have its own.

Folds: `zc` closes the fold the cursor's line is in, the innermost
that is not closed already, so a second `zc` closes the one around it;
`zo` opens the closed fold on the cursor's line, `za` does whichever of
the two fits, `zM` closes every fold and `zR` opens them all
(`fold.close`, `fold.open`, `fold.toggle`, `fold.close_all`,
`fold.open_all`). What can be folded goes by the syntax tree: every
node over more than one line, the outermost of those that start on a
line, and comments on lines that follow each other as one. A file with
no grammar folds where its language server says, when it has one that
does, and otherwise by indent: a line, and the lines indented further
after it. A closed fold shows its first line, a `▸` beside its number and how
many lines it hides after its end. `j`, `k`, `gj`, `gk`, `H`, `M`, `L`,
paging and relative line numbers count it as one line, and so do counts
and motions after an operator: what acts on whole lines (`dd`, `yy`,
`cc`, `>>`, `dj`, a selection of lines) takes in all of a closed fold it
starts or ends on. A search, a jump or an edit that comes to a line in it
opens it. Folds follow the text as it is edited.

`(set-option 'sticky-scroll true)` keeps the first lines of the
functions, types and modules the top of the view is in standing at its
top, one under the other, as VS Code's sticky scroll; in markdown, the
headings of the sections. They go by the syntax tree, so a file with no
grammar has none; a closure is not one. As a scope's end comes up the
view, its line is pushed up out of it. They take no more than a third
of the view, five at most, and never stand over the cursor's line. A
click on one goes to it. A tab can have its own.

Beside the line numbers, a bar marks the lines that are not as they
are at HEAD, the last commit: green for lines added, blue for lines
changed, and a red tick where lines were taken out. It follows the text
as it is typed, a moment after. What is staged is still a change from
HEAD, and keeps its mark until it is committed. HEAD is read again when
the window comes to the front and after `workspace.sync`, which the git
tab runs after each thing it does. A file git does not have, or a
file in no repository, has no marks. `]h` and `[h`
(`editor.next_hunk`, `editor.prev_hunk`) go to the first line of the
next and the previous change, around the ends of the file, and say
which of how many it is. `(set-option 'git-gutter false)` turns the
marks off; a tab can have its own.

The references to a name are kept as a list of places. So are the
places of the other commands that find several: more than one
definition, declaration or implementation, the callers and calls of a
function, the types above and below a type, and the other places of a
diagnostic. The symbols of the file are not kept. `]q` and `[q`
(`locations.next`, `locations.prev`) go to the next and the previous
place of the list, and the status bar shows which place of how many it
is. A count goes that many places (`3]q`). The list does not go around
at its ends. `]Q` and `[Q` (`locations.last`, `locations.first`) go to
the last and the first place. The command line has vim's names: `:cn`,
`:cp`, `:cfirst`, `:clast`, and `:cc`, which goes again to the place
gone to last, or with a number to that place (`:cc 3`). Each place gone
to is a jump, so `ctrl-o` goes back. The places follow the text: after
lines are added above a place, the place is still on the same text.
Each window keeps its last 10 lists; `:colder` and `:cnewer`
(`locations.older`, `locations.newer`) change which list is in use.
Programs make lists too: see `set-locations` in
[Scripting](lisp.md#what-a-program-can-find-out), and `make.mlisp` in
[the examples](examples.md).

`(set-option 'inlay-hints true)` shows what the language server says
inline of the text, dimmed, in the line where it goes: a variable's
type, the name of a parameter an argument is given for. They are asked
for when the text has been still for a moment, and again when the
server says it has more; until then they go with the text as it is
edited. They are not shown where lines wrap. A tab can have its own,
with `set-buffer-option`. `:editor.inlay_hint_insert` writes into the
text what the hint nearest the cursor on its line shows, as the type of
a variable, and `:editor.inlay_hint_goto` goes to what that hint names,
as where the type is defined. The server is asked for the hint whole
when it came with only what it shows.

`(set-option 'code-lens true)` shows after a line what the language
server has to run or to list there, its code lenses, dimmed: `Run`, `3
references`. `space l` lists them, to run one. They are asked for when
the text has been still for a moment, and again when a server says
they changed. They are not shown where lines wrap. A tab can have its
own, with `set-buffer-option`.

Where the language server can tell what each token is (a parameter, a
type, a macro), it is drawn as the server says, over what the syntax
tree makes of it. The tokens are asked for when the text has been still
for a moment, only what changed when the server can say so.
`(set-option 'semantic-tokens false)` leaves the colors to the syntax
tree; a tab can have its own. A server that can tell the tokens of a
part of a file is asked, in a file of more than 5000 lines, only for the
lines on screen and a screen on each side, and again as others come on
screen; one that can tell only those of a part is always asked so.

A color written in the text, as `#ff8000` in a style sheet, is drawn in
that color where the language server finds it.
`(set-option 'document-colors false)` leaves it as the rest of the text.

`(set-option 'format-on-type true)` has the language server set right
what was just typed, after the characters it names: the indent of a line
after a `}` or a new line. Its changes are made only if nothing more was
typed before they came.

`(set-option 'linked-editing true)` has the other part follow while one
of two parts that the language server says are to be the same is typed
in: the closing tag of an element, when its opening tag is changed. It
goes on until the cursor leaves the part, typing ends, or what is typed
is no longer what such a part holds, as a space in the name of a tag.
A tab can have its own of all three.

`(set-option 'theme "Catppuccin Mocha")` gives the window that theme's
colors, the text's and the syntax's, whatever the system's appearance;
`'("Catppuccin Latte" "Catppuccin Mocha")`, a light theme and a dark
one, goes by the appearance, and `nil` goes back to the light and dark
themes med has of itself. Themes are the files of `themes/` in the
configuration directory, in gpui-component's theme format, read at
startup and again as they change. `examples/themes/catppuccin.json` has
Catppuccin's Latte and Mocha, made from its palette
(<https://github.com/catppuccin/palette>, MIT licence), and
`:install_default_config` writes it there.

The editor's and the terminal's own colors are worked out from the
theme's: the color column and the indent guides are shades of the text,
a search is the theme's warning seen through, the git gutter is its
green, blue and red, and the terminal has xterm's sixteen. A theme can
say otherwise in a `"med"` section next to its `"colors"`, by the names
a program gives them (see `docs/lisp.md`); a name med does not have, or
a color it cannot read, is passed over:

```json
{ "name": "Catppuccin Mocha", "mode": "dark",
  "colors": { "background": "#1e1e2e" },
  "med": { "search": "#f9e2af59", "terminal-red": "#f38ba8" } }
```

`(set-option 'undo-file true)` keeps each file's undo history when it is
saved, as vim's `undofile`, and opening the file again, in this run or
another, takes it up: `u` goes back past the save, through the last 1000
changes. It is kept in med's state directory (`$MED_STATE_DIR`, else
`$XDG_STATE_HOME/med`, else `~/.local/state/med`), under `undo/`. A file
changed since by something else starts with no history. The option is
every tab's, read as files are opened and saved.

Where a file has a syntax tree:

| Key | Action |
| --- | --- |
| `if` `af`, `it` `at` | a function, a type: its body, or all of it |
| `ia` `aa` | an argument or parameter, with its comma |
| `ic` `ac` | a comment, lines that follow each other as one |
| `]f` `[f`, `]t` `[t`, `]a` `[a`, `]c` `[c` | the next / previous of each |
| `]x` / `[x` | select the node around the cursor, then the one around that; and back |

A file can have code of another language in it, and that code has the
colors of its own language:

- Markdown: the fenced blocks, what starts the file between `---` (YAML)
  or `+++` (TOML), the HTML, and the marks in the text (emphasis, code,
  links). A block names its language as the status bar does (`rust`), by
  an extension (`rs`), or by another name (`sh`, `shell`, `c++`, and
  `lisp` for med's own Lisp). A block with no language, or with one med
  has no grammar for, has no colors.
- HTML, Svelte and Astro: what is in `<script>` and `<style>`, and the
  `{expressions}` of Svelte and Astro.
- PHP: the HTML around the code.
- JavaScript and TypeScript: the comments with tags (`/** @param */`),
  and the templates after `css`, `sql`, `gql`, `graphql`, `json`, `yaml`,
  `js` and `ts`.
- Nix: the shell scripts (`buildPhase`, `shellHook`, `writeShellScript`
  and the like), and a string after a comment that names its language
  (`/* python */`).
- Dockerfile: the commands of `RUN`, and a heredoc.
- Haskell: quasiquotes (`[sql|…|]`, `[json|…|]`). Elm: `[glsl|…|]`. Lua:
  the C of `ffi.cdef`.

Code can have code in it in turn, three deep: the `<script>` of the
HTML in a Markdown file. A file has at most 512 such pieces of code, the
first there are (the marks in the text of a Markdown file are counted
apart, 4096 paragraphs), and a piece longer than 512 KiB stays as it is.

The keys above, folds, sticky scroll and comments go by the code the
cursor is in. `af` in a block of Rust is the function there; where the
code has no function around the cursor, it is the function of the file
that the code is in. `]x` goes from the code out to its block and the
section of the file. `]f` goes to the functions of every block. `gc`
comments a line as the language of its code does, and does nothing where
that language has no line comments; lines of two languages go by the
first of them. `gq` keeps that mark at the start of each line.
`(language-at)` gives a program the language at the cursor.

`(set-option 'injections false)` has all of a file read as its one
language, as if it had no code of others. A tab can have its own.


## Commands and key bindings

No key is wired to behaviour directly. Everything the editor can do is a
named command, and keys are bound to names in tables:

- The vim engine's commands (`motion.word_forward`, `operator.delete`,
  `insert.newline`, … — `med_vim::command_names()`). Counts, registers
  and operator + motion are grammar, and work with whatever keys are
  bound. Its stock layout is `examples/vim.mlisp`; `Keymap::vim()` in
  `med-vim/src/keymap.rs` is the same table, kept for the tests.
- The application's commands (`workspace.*`, `editor.*`), registered by
  each view in `Commands`, and the ones programs define (`tree.*`, `git.*`
  and `picker.*` are the examples').
- `examples/keys.mlisp`: the editor keys that reach outside the buffer
  (`gd`, the `space` leader keys), the keys of flash and the `⌘`
  shortcuts.
- `med/src/defaults.rs`: the names ex commands go by (`:w` is
  `workspace.save`), the one table that is built in, and the examples
  the init file `:install_default_config` writes uses.

Keys are written in vim notation (`<C-w>`, `<Space>f`, `<CR>`). Any command
can also be run by its full name, as in `:workspace.find_file`.

`:help` (`:h`) says what a command does: `:help w` or `:help
workspace.save` gives what it says of itself, the names the command line
knows it by, and every key bound to it, in the modes' tables, the
tabs', the panels' and `app`. Nothing in it is written by hand: the
page is made when it is asked for, so it has the keys and the commands of
the init file as they are then. `:help` alone lists every command, and
the vim engine's with their keys in normal mode. The pages come up in a
tab of their own, called `help`, which each `:help` reuses. With
`picker.mlisp`, `space :` (`⌘⇧P`) lists the commands in the picker, to
run one chosen by a few letters of its name or of what it does (see
[The example programs](examples.md)).

When a loaded file defined the command or bound a key, the page says
which file, and its module if it has one: "Defined in" under the
description, "bound in" after a key. If an earlier file did it first,
"over" names that one too, so it is easy to see which program took the
place of another's. What was typed in `:eval` names no file.

The tables are changed from the init file, `<config>/init.mlisp`, which is
run at startup, or from the command line with `:eval`:

```lisp
(bind 'normal "<Space>n" "workspace.next_tab")
(bind 'insert "jk" "insert.escape")
(bind '(normal visual) "gh" "editor.hover")   ; several modes at once
(bind-keys 'normal "Y" "y$")                  ; keys typed in place of others
(bind 'plugins.installed "x" "plugins.close") ; a panel's keys
(bind 'app "cmd-shift-t" "tree.toggle")       ; a shortcut of the window's
(unbind 'normal "gt")
(set-option 'font-size 16)                    ; also font-family, the font settings
                                              ; below, terminal-split, lsp, key-timeout,
                                              ; auto-pairs, format-on-save,
                                              ; code-actions-on-save, format-on-type,
                                              ; tab-width,
                                              ; relative-number, scroll-off, cursor-line,
                                              ; color-column, wrap, text-width,
                                              ; inlay-hints, code-lens,
                                              ; semantic-tokens, document-colors,
                                              ; linked-editing, indent-guides,
                                              ; whitespace, sticky-scroll,
                                              ; injections,
                                              ; git-gutter, undo-file, theme,
                                              ; recovery, recovery-delay,
                                              ; recovery-max-size,
                                              ; project-env, med-examples-dir
```

The font of the editor and of the terminal:

```lisp
(set-option 'font-family "JetBrains Mono")   ; nil for the theme's
(set-option 'font-size 14)
(set-option 'ui-font-size 15)                ; nil for the theme's
(set-option 'line-height 1.5)                ; times the font size, 1 to 4
(set-option 'font-weight 'medium)            ; or 100 to 900
(set-option 'font-features '("ss01" ("cv01" 2)))   ; OpenType features
(set-option 'ligatures false)                ; calt and liga off
(set-option 'font-fallbacks '("PingFang TC"))      ; for what the font lacks
(set-option 'terminal-font-family "Iosevka Term")  ; nil for the editor's
(set-option 'terminal-font-size 13)                ; nil for the editor's
(set-option 'terminal-line-height 1.4)
```

The terminal takes the editor's weight, features, ligatures and
fallbacks. Bold text is drawn at 700 whatever the weight. Popups, the
status bar and the fixed-width text of panels take the editor's font too.

`font-size` is the size of a file's text: in the editor, in its Markdown
preview, and in the popups over it, which are a little smaller and grow
with it. `ui-font-size` is the size of the rest: tabs, the title and
status bars, panels and the spacing they are laid out by. It is the
theme's `rem`, 16 unless the theme file says otherwise, and the window's
own text is 13 at 16.

The modes are `normal`, `visual`, `operator` and `insert`. A panel's table
goes by the panel's name, or by its name and a part of it
(`plugins.installed`).
`app` is the table of the shortcuts that work wherever the keyboard is,
written as the window system has them (`cmd-shift-p`). `bind` refuses a
command that does not exist.

A tab can have keys of its own, in tables a program names with
`defkeys`. The tab looks a key up in its tables first, and what none of
them knows in its mode's:

```lisp
(defkeys 'listing)
(bind 'listing "<CR>" "user.open")          ; in normal mode
(bind 'listing.insert "<C-j>" "user.next")  ; also .visual, .operator
(set-buffer-keys '(listing))                ; the tab up is in it, nil for none
(buffer-keys)                               ; => ("listing")
```

A key a table binds is run at once, even where the mode's table has
longer bindings that start with it. `:workspace.reload_init` runs the file
again; what is wrong with it is said in the status bar, with the line.
First it forgets everything programs did: the names they defined, their
commands, every key they bound, their panels, hooks, timers, colors and
language servers, and the options go back to what they were before a
program set them. So a line taken out of the file is undone too. A tab a
program made keeps what the program gave it (its tables of keys, what
`:w` does there, its own options and marks), and finds the program as the
file defines it again.

A tab can have options of its own as well: `tab-width`,
`relative-number`, `format-on-save`, `code-actions-on-save`, `format-on-type`, `auto-pairs`, `scroll-off`,
`cursor-line`, `color-column`, `wrap`, `text-width`, `inlay-hints`, `code-lens`, `semantic-tokens`,
`document-colors`, `linked-editing`, `indent-guides`, `whitespace`, `sticky-scroll`, `injections`, `git-gutter` and `ligatures` (the others are the window's or the application's). Its own value goes before the one `set-option` gives
every tab, until it is reset. With
`buffer-entered`, which is told of every file that comes up, and
`buffer-language`, an option can go by the language:

```lisp
(set-buffer-option 'tab-width 8)            ; the tab up's own
(reset-buffer-option 'tab-width)            ; back to set-option's
(buffer-language)                           ; => "markdown", "text" for none

(add-hook 'buffer-entered
  (fn (path)
    (when (= (buffer-language) "sql")
      (set-buffer-option 'format-on-save false))))
```

`on-filetype` does the same in fewer words. Its function is called with
the path each time a file of one of the types comes up, after
`buffer-entered`. A type is an extension (any case, with or without the
dot), which works for files med has no language for, or a language as
`buffer-language` names it:

```lisp
(on-filetype '("v" "sv")                    ; Verilog: <= is not ≤
  (fn (path) (set-buffer-option 'ligatures false)))
(on-filetype 'sql
  (fn (path) (set-buffer-option 'format-on-save false)))
```

A command can be written there too. It is a function of no arguments, and
from then on a name like any other: for keys, for the command line, and
for `run`, which runs a command by any name the command line knows it by.

```lisp
(defcommand "user.save-and-close" "Write the file, then close its tab"
  (fn ()
    (run "workspace.save")
    (run "workspace.close_tab")))
(bind 'normal "<Space>x" "user.save-and-close")

(defcommand "user.note" "Open the note named on the command line"
  (fn () (run "workspace.edit" (str "notes/" command-arg ".md"))))
```

`:user.note today` opens `notes/today.md`. Besides `command-arg`, the rest
of the command line, there are `command-bang` (was there a `!`) and
`command-count` (the count typed before the key, or `nil`), which `run`
takes as a third argument: `(run "motion.down" "" 3)`.
`command-range` is the lines a range before the name gave, the first and
the last, counted from 1, or `nil`: for `:2,4user.note` it is `(2 4)`. A
command that does not look at it runs as ever.
`(current-file)` and `(project-root)` say where the editor is. A command
cannot take the name of one of the editor's own.

An operator can be written too. `defoperator` takes a name, a
description and a function. A key bound to the name is then an operator,
as `d` is: it waits for a motion or a text object, takes a count, acts on
what is selected in visual mode, and with the last key of the binding
again it takes the line (`gss`). The function is called with where the
text starts and where it ends, the place just past it, each a `(line
column)` counted from 1, and `'chars` or `'lines`. The operator changes
nothing by itself: what the function changes is a step to undo, and `.`
gives the function the same again from where the cursor is.

```lisp
(defoperator "user.bracket" "Put the text in brackets"
  (fn (start end kind)
    (edit start end (str "[" (buffer-text start end) "]"))))
(bind '(normal visual operator) "gb" "user.bracket")

(defoperator "user.sort-lines" "Sort the lines of what it is given"
  (fn (start end kind)
    (feed-keys (str ":" (nth 0 start) "," (nth 0 end) "sort<CR>"))))
(bind '(normal visual operator) "gs" "user.sort-lines")
```

`gbiw` puts the word in brackets, and `gsip` sorts the paragraph. An
operator is not a command to run, and `:user.bracket` says so. It is
forgotten when the init file is run again, as a command is.

A key that is a binding by itself and also starts longer ones (`space`, which
moves right) waits a second for the rest before acting. `(set-option
'key-timeout 300)` gives it another time, in milliseconds, and `nil` has it
wait for the next key however long that takes.

## Language servers

A file is served by the language servers of its language that are found
on the project's `PATH`. med has servers of its own for the languages it
knows (`rust-analyzer`, `clangd`, `basedpyright-langserver` or else
`pyright-langserver` or else `pylsp`, `typescript-language-server`,
`gopls`, …), each known by the name of its program; `(lsp-servers)` lists
them all. The init file changes them, turns them off and adds others:

```lisp
; One of med's: what is given changes, the rest stays.
(lsp-server "rust-analyzer"
  :settings '(:rust-analyzer (:check (:command "clippy") :cargo (:features "all"))))
(lsp-server "pylsp" :enabled false)

; One of your own needs a command and the languages it serves.
(lsp-server "eslint"
  :command "vscode-eslint-language-server" :args '("--stdio")
  :languages '("javascript" "typescript" "tsx")
  :settings "{\"validate\": \"on\", \"run\": \"onType\", \"quiet\": false,
              \"useESLintClass\": false, \"experimental\": {}, \"nodePath\": \"\",
              \"problems\": {\"shortenToSingleLine\": false},
              \"rulesCustomizations\": [], \"onIgnoredFiles\": \"off\",
              \"codeActionOnSave\": {\"enable\": false, \"mode\": \"all\"},
              \"codeAction\": {\"disableRuleComment\": {\"enable\": true, \"location\": \"separateLine\"},
                             \"showDocumentation\": {\"enable\": true}},
              \"workingDirectory\": {\"mode\": \"auto\"}}")
```

Some servers, as eslint, read nothing they are not given: their
settings are all of what their documentation (or nvim-lspconfig's
configuration of them) lists.

`:settings` is what the server is answered when it asks for its
configuration (`workspace/configuration`, a section at a time, as
`"python.analysis"`), and is sent to it once it has started;
`:init-options` goes with `initialize`. Both are written as lists of
keywords and values, `'(:a 1 :b (:c true))` being `{"a": 1, "b": {"c":
true}}` and any other list an array, or as a JSON string, as a server's
documentation has them. `:enabled false` keeps a server from starting.

A language med does not know is named with `deflanguage`, which gives its
files a language for `buffer-language` and its servers. It has no
highlighting unless `:grammar` names one of med's languages (or its
grammar) to read it with:

```lisp
(deflanguage "gdscript" :extensions '("gd") :comment "#" :tab-width 4)
(lsp-server "godot" :command "nc" :args '("localhost" "6005")
  :languages '("gdscript"))
(deflanguage "jsonl" :extensions '("jsonl") :grammar "json")
```

Its options are `:extensions`, `:filenames` (`"Justfile"`), `:lsp-id` (the
`languageId` servers are told, the name by default), `:comment`,
`:tab-width`, `:expand-tab` and `:grammar`. Named after one of med's
languages, it adds to that one's files and keeps its highlighting.

Every server of a file's language serves it, in the order they were set
up, but of med's own that are alternatives, as the three for Python, the
first one found. All of them are told of the file's text, and the
diagnostics, code actions, completions and hover of all of them are
shown, hover one server's under another's; a code action is run by the
server that offered it. Completions are asked of every server that
offers them, but after a character that triggers them only of the
servers that named that character; among equal matches, those of the
first server come first. Everything else (definition, references,
rename, signature help, inlay hints, formatting) goes to the first that
says it can do it.

A server keeps what it was started with: after the init file is changed
and run again (`:workspace.reload_init`), `:workspace.reload_env` starts
the servers again with what it now says.

A diagnostic is underlined in the color of how severe it is, and its
first line is said after the end of the line. With the cursor on its
line the status line says that too, and after it where it is from, as
`rustc(E0308)`. `K` shows all of it: the whole message, a link to the
page that tells of its code when the server names one, and the other
places it is about, as where a name was first defined. Text a server
says is of no use, as a variable never read, is dimmed, and text that
names what is not to be used any more is struck out. A hint that says
only one of those two things is not underlined.

In the completion menu, a name that is not to be used any more is
struck out. What the item chosen says of itself at length, its
documentation, is shown beside the list; its server is asked for it
when the item came without. A command that comes with a completion is
run once it is put in, as the one that asks for the signature of a
function just completed.

`:rename` with no name after it asks the server what would be renamed
at the cursor (`textDocument/prepareRename`), and opens the `:` line
with the name it has now, to be changed. If nothing there can be
renamed, the status line says so, in the server's words when it gives
any.

A server can make files and move them as part of an edit, as a code
action that moves a function to a file of its own. A tab goes with its
file. Nothing is made or moved over what is there already, and no file
is deleted: the edit stops there, and the status line says why. When a
file or a directory is moved in med, with `rename-file` in a program or
in dired, the servers that asked are told first, and what they say is
to change with it is changed, as the lines that import it
(`workspace/willRenameFiles`). They are waited for two seconds, and
told again once it is moved.

Some servers give the diagnostics of a file only when asked
(`textDocument/diagnostic`). med asks when a file is opened, when its
text has been still for a moment, when it is written, and when the
server says what it would answer has changed. A server whose word on one file may depend on
another is asked about all of its open files after any of them changes.
What a server says when asked is shown with what the servers say by
themselves. Only open files are asked about: what such a server would
say of the rest of the project is not shown.

Code actions are listed with the ones their servers prefer first. A
server may offer an action without the edit it makes; it is asked for
that when the action is chosen, and the action is not run if the text
changed meanwhile. `(set-option 'code-actions-on-save
'("source.organizeImports" "source.fixAll"))` has the actions of those
kinds made of a file before it is written, and before it is formatted
if `format-on-save` is on: of each kind, in the order given, the first
action the file's servers have. Only what it edits of that file is done,
and a server that takes more than a moment is not waited for. A tab can
have its own, with `set-buffer-option`.

What a server asks to have shown (`window/showMessage`) is shown in the
status line, its first line. `:workspace.lsp_log` opens a tab with all
that the servers said since med started: those messages, what they only
log, and what they write to stderr, each line after the name of its
server. A server that does not start, or ends by itself, is named there
too. The tab has what was said when it was opened; run the command again
for what came after.

A server can also ask something and offer answers to choose from
(`window/showMessageRequest`), as rust-analyzer does when it wants to
load the project again. The status line then shows which server asks,
and the first line of what it asks. `:workspace.lsp_answer` lists the
answers under the whole question, over the file being edited, with one
more that is none of them: `j`/`k` move, `Enter` or the row's number
chooses, and any other key closes the list. The answers are not listed
by themselves, so that a key meant for the text does not choose one. A
question waits until it is answered, and the list can be opened again.
When more than one server asks, the oldest question is answered first,
and the next is shown after it.

Some things are asked of one server alone, as they are not of the
protocol all servers speak. The server is known by what it says it is,
or by its program or its name in `lsp-server`; with no such server for
the file, the status line says so. Of rust-analyzer: `space c m` shows
what the macro under the cursor comes to, in the tab `macro expansion`,
which the next macro asked about takes over; `space c p` goes to the
`mod` that declares the module the cursor is in; `space c r` lists what
can be run where the cursor is, as `space l` does the lenses, and runs
the one chosen in a terminal, from the directory of its crate; `space c
k` opens the page of the name under the cursor in the browser.
`:ssr search ==>> replace` makes code of one shape into code of another
wherever it is in the project, in the files that are open and on disk
for the rest: `:ssr foo($a, $b) ==>> ($a).foo($b)` makes `foo(y + 5, z)`
into `(y + 5).foo(z)`. A `$name` stands for any expression, type,
pattern or item, and `${name:kind(literal)}` for a literal only. The
names of a rule are those that can be used where the cursor is: code is
found by what a name means, however it is written there, and what is
put in is written as it can be in its place. `:ssr!` changes only what
was last selected, and `space c s` opens the `:` line with the one or
the other. The status line says how many changes were made in how many
files, that nothing matches, or what rust-analyzer says is wrong with
the rule. The changes to an open file are undone with `u`, in that
file; those written to a file that is not open are not undone here.
`:editor.open_cargo_toml` goes to the `Cargo.toml` of the file's crate.
`:editor.reload_project` has rust-analyzer read the project again, as
after a change to a `Cargo.toml` it did not see, and
`:editor.rebuild_macros` has it build the procedural macros again. What
rust-analyzer says is wrong with it (`experimental/serverStatus`), as a
project it could not read, stays after its name in the status line, its
first line, until it is right again, and all of it is in
`:workspace.lsp_log`. Of clangd: `space c h` goes to the header of a
source file, or to the source file of a header, where the cursor last
was in it.

A server can ask to be told of files that change on disk
(`workspace/didChangeWatchedFiles`), as gopls does for the files of a
module. med then watches the project's directory, all but `.git`, and
tells each server of the files it asked about, whatever changed them: a
`git checkout`, a program that writes code. The watch starts when the
first server asks.

A request whose answer is no longer waited for, as the completions for
what was typed a moment ago, is taken back (`$/cancelRequest`). When med
quits, or the servers are started again, each is told to end
(`shutdown`, then `exit`) and is killed only if it does not.
