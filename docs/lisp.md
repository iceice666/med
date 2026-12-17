English | [繁體中文](lisp.zh-TW.md)

# Scripting

## Panels

A program adds panels: sidebars to the left or right of the editor, strips
at the bottom of the window, popups over the editor, and whole screens in
its place.

```lisp
(def notes '("call Ada" "ship it"))

(defpanel 'notes :at 'right :width 240
  (fn (panel)
    (col :width 'full :height 'full :bg 'sidebar
      (text "Notes" :bold true :padding-x 12 :height 32)
      (rows notes :grow true
        (fn (note)
          (row :width 'full :height 24 :padding-x 12
               :hover (list :bg 'list-hover)
               :on-click (fn () (set! notes (filter (fn (n) (not (= n note))) notes)))
            (text note)))))))

(defcommand "user.notes" "Show or hide my notes" (fn () (toggle-panel 'notes)))
(bind 'normal "<Space>n" "user.notes")
```

`defpanel` takes a name, the options `:at` (`'left`, `'right`, `'bottom`,
`'popup`, `'full`, `'status` and `'title` for [the bars](#the-bars), or
`'tab` for [tabs](#panels-in-tabs)), `:width`, `:shown` (up from the start) and
`:contexts` (below), and a layout. `show-panel`, `hide-panel` and `toggle-panel` put it up and
away, and `panel-shown?` asks. A popup is as tall as what is in it, and a
click beside it or escape puts it away. A panel at the bottom is as tall as
what is in it too, goes across the window above the status bar, and stays
there under a `'full` panel; it takes no key and no click from what is
above it, which makes it the place for what is shown while a command is
being typed. `set-layout` gives a panel that is already defined another
layout.

### The bars

The status bar and the title bar are the window's own until a program
gives one a layout: a panel at `'status` is drawn in place of the status
bar, and one at `'title` in the title bar, which can still be dragged to
move the window and double-clicked to zoom it, and on macOS starts after
the window's buttons. Such a panel is up once it is defined;
`hide-panel` gives the window its own bar back, and so does a layout
that fails, which the status bar then says, until the panel is given a
layout again. With several up, the one defined last is drawn. The
window's own title bar shows the project's directory, and a click on it
runs `workspace.switch_project`: the picker's list of projects if
`picker.mlisp` is loaded, or else a directory to choose.

```lisp
(defpanel 'mine :at 'status
  (fn (panel)
    (row :width 'full :height 24 :padding-x 8 :gap 12 :align 'center :bg 'status-bar
      (text (or (get panel :cmdline) (get panel :path) "") :grow true)
      (text (str (get panel :line) ":" (get panel :col))))))
```

Besides what every panel has, a bar's `panel` has what the window's bars
show, `nil` where there is nothing to show:

| Name | Is |
| --- | --- |
| `:title` | the window's title, `"src/main.rs — med"` |
| `:directory` | the project's directory, home as `~`: `"~/code/med"` |
| `:mode`, `:mode-label` | the mode, as `(mode)` has it, and as the status bar names it: `'normal`, `"NORMAL"` |
| `:path`, `:scratch` | the file being edited, from the project's root; the name of a tab that is no file |
| `:modified` | whether it has changes that are not written |
| `:line`, `:col` | where the cursor is, counted from 1 |
| `:language` | `"rust"`, or `"text"` |
| `:cmdline` | the command line while it is typed, `":wq"` or `"/foo"` |
| `:cmdline-before`, `:cmdline-after` | the command line on each side of its cursor, `":w"` and `"q"`; the two make `:cmdline` |
| `:cmdline-preedit` | what the input method is composing at the cursor, not yet typed |
| `:message` | what was last said, until the next key |
| `:diagnostic` | the first line of the diagnostic at the cursor |
| `:pending` | the keys of a command typed so far, `"2d"` |
| `:recording` | the register a macro is being recorded into |
| `:errors`, `:warnings` | how many diagnostics of each, in every file |
| `:lsp` | what the file's language server is doing |
| `:branch` | the branch the project is on |

With no file open there is an empty `[No Name]` tab, which the next
file opened takes the place of: it has a `:mode`, but nothing that comes
from a file. A status bar that leaves out `:cmdline` has `:` typed blind.
To draw the command line's cursor, put `(caret)` between
`:cmdline-before` and the rest: it has no width, but the input method
puts its window where it is, which with no `(caret)` is the corner of
the bar.

```lisp
(row :grow true :nowrap true
  (text (get panel :cmdline-before))
  (caret)
  (text (or (get panel :cmdline-preedit) "") :underline true)
  (text (str "▏" (get panel :cmdline-after))))
```

[`examples/statusline.mlisp`](../examples/statusline.mlisp) is the window's own
status bar, and the colors of the bars are `'status-bar`, `'title-bar`,
`'title-bar-border` and `'tab-bar`.

### Layouts

How a panel looks is its layout: a function that is called each time the
panel is drawn and describes it.

| Function | Makes |
| --- | --- |
| `(row styles... children...)`, `(col ...)` | a row or a column of its children |
| `(text value styles...)` | text |
| `(grid :columns list styles... rows...)`, `(grid-row styles... cells...)` | rows of boxes lined up in columns: each row a `grid-row` with a box for each column; see [A layout as text](#a-layout-as-text) |
| `(rows list styles... function)` | a list that scrolls; the function describes a row |
| `(input name styles...)` | a line to type in |
| `(markdown value styles...)` | text read as Markdown: headings, lists, code, tables, links |
| `(image src styles...)` | a picture: see [Pictures](#pictures) |
| `(caret styles...)` | where a bar draws the command line's cursor, for the input method |

Styles are `:name value` pairs: `width` and `height` (pixels or `'full`),
`grow` (`true`, or a share of the room next to others that grow), `shrink`,
`padding-x` `padding-y` `padding-left` `padding-right`, `offset-x` and
`offset-y` (pixels to move it right and down from where it is laid out,
leaving what is around it where it is), `gap`, `align` and
`justify` (`'start` `'center` `'end`, and `'between`), `bg`, `color`,
`border` `border-top` `border-right` `border-bottom` `border-left`,
`border-color`, `rounded`, `size` (of text), `bold`, `underline`, `mono`,
`nowrap`, `clip`, `truncate` (in a tab of text: on one line, cut short
with `…`); `hover`, a list of styles for under the pointer, as in
`(list :bg 'list-hover)`; `on-click`, a command's name or a function; and
`on-scroll` and `on-drag`, functions called with `dx` and `dy`, how far in
pixels a wheel or trackpad scrolled the box, or the pointer moved with
the button held down on it since the last call. A
color is one of the theme's (`'sidebar`, `'muted-foreground`,
`'list-active`, `'warning`…) or `"#rrggbb"`.

The theme's colors are `accent` `accent-foreground` `background` `border`
`danger` `foreground` `info` `link` `list-active` `list-hover` `muted`
`muted-foreground` `popover` `popover-foreground` `primary` `selection`
`sidebar` `sidebar-border` `sidebar-foreground` `status-bar` `success`
`tab-bar` `title-bar` `title-bar-border` `warning`, and the theme file's
`base.*` colors: `red` `green` `blue` `yellow` `magenta` `cyan`, each
with a `-light` one (`'red-light`). Med's own are `cursor-inactive` (the outline of the
cursor of a pane the keyboard is not in), `color-column`
`indent-guide` `indent-guide-active` `whitespace` `fold` `search` `flash-target`
`flash-label` `flash-label-foreground` `git-added` `git-modified`
`git-deleted` `diff-added` `diff-added-word` `diff-removed`
`diff-removed-word` `diff-filler` (behind the lines of a diff, the words
a change took, and where one side has no line) `diagnostic-error` `diagnostic-warning` `diagnostic-info`
`diagnostic-hint` `terminal-foreground` `terminal-background`
`terminal-cursor` `terminal-selection` `popup-overlay` (behind a popup
panel), and the terminal's sixteen, `terminal-black`
`terminal-red` `terminal-green` `terminal-yellow` `terminal-blue`
`terminal-magenta` `terminal-cyan` `terminal-white` and each with
`bright-` (`'terminal-bright-red`); a theme file can give them too (see
`docs/keys.md`). A layout that names one follows the theme as it
changes. A program can read them, and put its own in their
place:

```lisp
(theme-color 'red)                    ; "#f38ba8", of the theme in use
(theme-color 'selection)              ; "#9399b24d": seen through
(set-theme-color 'accent "#cba6f7")   ; over every theme from now on
(set-theme-color 'accent 'magenta)    ; or another of the theme's
(set-theme-color 'accent nil)         ; the theme's own again
```

The colors a program put in place stay over whichever theme is put on
next, until it takes them away or the init file is run again. A
program that keeps a color of `theme-color`'s is told when a theme
brings other colors, with the `theme-changed` hook, which gets the
theme's name; that is also where to put colors of its own for one
theme and not another. The theme the init file picks is put on before
there is a window to tell, so read the colors once the theme is set.

A style given `nil` is left alone and a `nil` child is no child, so what
depends on a value is written with `if`, `when` and `cond`. A child can
also be a string, or a list of children, as `map` makes.

The layout's `panel` has `:name`, `:file` (the file being edited, or
`nil`), `:root` and `:focused`. Anything else a panel shows is the
program's own: what it keeps with `def` and changes with `set!`. Panels are
drawn again after any program has run, so a click that changes a value
shows at once.

`rows` draws only the rows in view, which must all be the same height. Its
function is called with one of the list's values, and with where in the
list that is if it takes a second argument. `:reveal` names the row to keep
in view and `:top` the row to have at the top: the list scrolls when either
changes.

An `input` keeps its own text. `:placeholder` is shown while it is empty,
`:on-change` is called with the text whenever something is typed, and
`:on-submit` on enter. `(input-text panel name)` reads it and `(set-input
panel name text)` writes it. `set-input` does not call `:on-change`. Both
functions are called a moment after the key, with the text the input has
then: if a program has set the text since, they get the text it set.

`markdown` is as tall as what it shows, unless it is given `:scroll true`:
then it is as tall as its styles make it (`:grow true`, or a `height`) and
scrolls the rest.

A layout only describes: it cannot bind keys or run commands while it is
being drawn, though the functions it gives `on-click`, `on-scroll`,
`on-drag` and an input can when
they are called. One that fails is drawn as its error message.
A layout runs every time its panel is drawn, so it gets far fewer steps
than other programs (200,000, the rows of a `rows` each as many).
`:lisp-stats` shows what drawing each panel cost the last time: the
steps its layout took and how long, and the same for the rows of its
lists that were shown, all together.

### The keyboard

`(focus-panel name)` puts a panel up and gives it the keyboard, which goes
on to its input if it has one; `(panel-focused? name)` asks, and
`(focus-editor)` gives the keyboard back. A click on a panel leaves the
keyboard where it was. A panel that is put away while it has the keyboard
hands it back to where it came from.

A panel with the keyboard looks its keys up in the table of its own name:

```lisp
(defcommand "user.close-notes" "Put my notes away" (fn () (hide-panel 'notes)))
(bind 'notes "q" "user.close-notes")
```

`:contexts` names other tables, most specific first: a list, or a function
that gives one, for a panel whose keys depend on what it is showing. The
plugins screen's is `(fn () (list (str "plugins." plugins-tab) "plugins"))`. After
them every panel but a popup looks in `panel`, a table they all share: the
example keys bind `:` there to `workspace.command_line`, which opens the
command line of the pane being edited (`(run "workspace.command_line"
"e ")` opens it with `e ` on the line to start with). A key that types a character skips
`panel` while the panel's input has the keyboard, so an input keeps the `:`
typed in it. A key that no table knows goes on to the panel's input. With
an input method on (for Chinese or Japanese, say), macOS gives a letter typed while the input has
the keyboard to the input first, and no table sees it: a key of a panel
with an input is better a ctrl key or one that types nothing (`<Up>`). Keys
that start with a ctrl key and wait for more, as `<C-w>h`, still reach the
tables: the panel takes the keyboard from its input until they are done.
While the input method is putting a word together (the text underlined),
every key is its own, ctrl keys too.

### Panels in tabs

A panel defined `:at 'tab` opens in a tab of a pane, as a file does,
and not beside the editor. It can have many tabs, each opened with a
value of its own that its layout reads as `:arg`, so that the same panel
can show two things side by side.

```lisp
(defpanel 'pr :at 'tab
  (fn (panel)
    (col :width 'full :height 'full :padding-x 12
      (text (str "Pull request " (get panel :arg)) :bold true :height 32))))

(open-panel-tab 'pr 12 :title "#12")                ; in a tab here
(open-panel-tab 'pr 15 :title "#15" :split 'right)  ; in a new pane beside it
```

| Function | Does, or gives |
| --- | --- |
| `(open-panel-tab name [arg] [:title t] [:split 'right\|'down])` | goes to the tab of the panel opened with `arg`, or opens one, in the pane being edited or in a pane split off to the right or below: its number |
| `(panel-tab)` | the tab being edited, if it is a panel's: `(:id :name :arg :title)`, else `nil` |
| `(panel-tabs)` | every panel's tab, from the top left pane, shown or not |
| `(set-panel-tab-title id title)` | calls the tab `title`, or after its panel for `nil`; `false` if there is no such tab |
| `(close-panel-tab id)` | closes the tab; `false` if there is no such tab |

Opened again with the same panel and an equal value (`'(2 "b")` is
`(list 2 "b")`), a tab is the same tab, brought over to the pane being
edited as a file's is. Without a title a tab is called after its panel;
without a value a panel has one tab. `:title nil` and `:split nil` are
as if not given. A layout in a tab is told `:arg`
and the tab's number as `:tab`, and `:file` is `nil`: a tab is no file,
and `workspace.save` (`cmd-s` in the example keys) has nothing to
write there. `show-panel` and `focus-panel` are
not for a panel for tabs, and `open-panel-tab` is only for one;
`input-text` and `set-input` take a tab's number in place of a name.
`(panes)` gives the number of the tab a pane shows as `:panel`.

A tab has the keyboard while it is shown in the pane being edited, and
hands it on to its input if it has one. It looks its keys up in its own
table, or its `:contexts`, then in `panel-tab`, which every tab shares,
and last in `panel`. The example keys bind `<C-w>` in `panel-tab`, to move
between panes, and `:` in `panel`: the commands typed on that command line
act on the tab's pane, so `:q` closes the tab and `:e` opens a file beside
it. A command finds out with `(panel-tab)` which tab its key was typed
in:

```lisp
(defcommand "user.pr-refresh" "Fetch the pull request again"
  (fn () (message (str "Fetching #" (get (panel-tab) :arg)))))
(bind 'pr "r" "user.pr-refresh")
(add-hook 'panel-tab-closed
  (fn (id name arg) (when (= name "pr") (message (str "#" arg " closed")))))
```

The `panel-tab-closed` hook is called with a tab's number, its panel's
name and its value when the tab is closed (`close-panel-tab`, `:q`,
closing the other tabs), for a program to let go of what it kept for it;
not when the window closes. Tabs of panels are not kept for next time.
Running the init file again leaves them open: the panel defined anew
draws them, and a tab whose panel is not says why.

### Pictures

`(image src styles...)` draws a picture: a file, by a path from the
project's folder or from `/`, a `file:` or `data:` URL, or one on the
web, which curl fetches. It can be a png, jpeg, gif, webp, svg, bmp,
tiff, ico or avif. Besides styles it takes `:fit`, how the picture fills
a box of another shape: `'contain` (all of it, as large as fits; the
default), `'cover` (all of the box, cutting off what does not fit),
`'fill` (stretched), `'scale-down` (as `'contain`, but never larger than
it is) or `'none` (as large as it is). Without `:width` and `:height` it
is as large as the picture; in `rows`, where every row is as tall, give
it a height. Until it is loaded its box is empty, and one that cannot be
loaded says so. `:hover` and `:on-click` are as for anything else.

```lisp
(defpanel 'shots :at 'right :width 220
  (fn (panel)
    (col :gap 8 :padding-x 8
      (image "docs/shot.png" :width 'full :height 120 :fit 'cover)
      (image "https://example.com/logo.svg" :height 32))))
```

`(image-size src)` is `(width height)` of the picture in a file or a
`data:` URL, read from the start of the file, or `nil`: for one on the
web, or what is no picture. An SVG's is the size it is drawn at, from
its `width` and `height` or else its `viewBox`. A layout scales a picture by it, as
`(image src :width (* 2 (first size)) :height (* 2 (nth 1 size)))`.

A panel keeps the pictures it has loaded until it is closed, or for a
tab until the tab is. When med reads the disk again (the window comes to
the front, `workspace.sync`, med writes a file), a picture whose file
changed is read again. A picture that moves, a gif or a webp, plays while
the window is in front, and the panel's layout is called for every frame
of it, about a hundred times a second: keep the layout of such a panel
quick. The pictures in a panel's `markdown` are found from the project's
folder too.

`(open-with extensions function)` hands the files with those extensions
(a string or a list of them, in any case, with or without the dot) to the
function, with their whole path, in place of an editor: `:e`,
`open-file`, the file tree and the picker open them by it. `nil` for the
function gives them back to editors. A file already open in an editor
stays there. `(open-as-text path)`, and the command
`workspace.open_as_text`, open a file in an editor all the same: an SVG,
say, to change. With no file name the command opens the one the panel's
tab it is run in was opened with, if that is a path.

```lisp
(open-with '("png" "jpg" "svg")
  (fn (path) (open-panel-tab 'viewer path :title (path-name path))))
```

[`examples/images.mlisp`](../examples/images.mlisp) is such a viewer:
the project's pictures in a sidebar, and a tab for each, zoomed with `+`
and `-` and moved with `h` `j` `k` `l` or the mouse.

### What a program can find out

What takes time is given a function to call with the answer, and returns
at once.

| Function | Gives |
| --- | --- |
| `(current-file)`, `(project-root)` | where the editor is |
| `(recent-projects)` | the directories windows were opened on, the last first, those still there |
| `(open-project dir)` | brings up the window on a directory: the one open on it, or a new one |
| `(recovery-files)` | the files of the project with unsaved changes kept since a med stopped: `((:path :time :stale)...)`, the path from the root, when they were kept in seconds since 1970, and whether the file changed since, so that only `:recover` takes them |
| `(save-files)` | writes every file of the window with unsaved changes as the text is, not formatted as `:w` would, and not a file changed on disk since it was read, one in the middle of an insert or a tab of no file; says nothing, and gives the paths written |
| `(buffer-language)` | the language of the tab up, as the status bar names it: `"rust"`, `"text"` for none |
| `(open-file path [line [column]])` | the file in a tab, at a place counted from 1 |
| `(set-locations places [:title text] [:replace true])` | makes the places the list that `]q` and `:cn` go through, and leaves the cursor where it is. A place has at least `:path` and `:line`; without `:col` the column is 1, without `:text` the text is that of the line, and its other fields are kept. With `:replace`, the list in use is replaced if it has the same title. Gives the number of places |
| `(locations)` | the list in use: `(:title :index :count :list :lists :places)`. `:index` is the place gone to last, from 0, or `nil`; `:list` and `:lists` say which of the lists kept it is, from 1; the places are as `grep`'s, where they are now, each with its `:index`. `nil` with no list |
| `(location-go n)` | goes to place `n` of the list, from 0, as `:cc` does; whether there is such a place |
| `(list-dir path [all])` | what is in a directory: `((:name :path :dir)...)`, without what git ignores unless `all` |
| `(path-name p)`, `(path-parent p)`, `(path-join a b...)` | parts of paths |
| `(file-exists? path)`, `(dir? path)` | whether anything is there; a directory |
| `(file-info path)` | what is there, a link and not what it points to: `(:name :path :kind :dir :size :modified :mode :links :uid :gid :target)`, or `nil` |
| `(regex-match pattern text)` | the first match and each group's, or `nil` |
| `(regex-replace pattern text replacement)` | every match replaced, `$1` and `${name}` being a group's |
| `(spawn program arguments dir function)` | runs a program, in `dir` or the project for `nil`, in the project's environment; the function gets `(:status :out :err)` and `nil`, or `nil` and why it could not be run |
| `(walk-files function)` | every file of the project, as paths from its root |
| `(fuzzy query list limit [fields])` | the texts a few letters mean, best first, matched as paths. With `fields`, a name or a list of names, `list` is rows such as `(:label "a" :detail "b")`, and the rows are given that have the letters, in that order, in the values after those names. The best are first, and rows that fit as well keep their order. Each word of the query must be found, and a capital letter fits only a capital letter. With no query, the first `limit` are given as they are |
| `(grep query limit function)` | matching lines: `((:path :file :line :col :text)...)` |
| `(workspace-symbols query limit function)` | the symbols of the project the language servers running find, as `grep`'s places with the kind and name as `:text` |
| `(structural-search pattern language limit [replacement] function)` | code that has the pattern's shape, as `grep`'s places with `:end-line :end-col :match :captures`, and `:replacement` given one: see [Code by its shape](#code-by-its-shape) |
| `(structural-check pattern language [replacement])` | what is wrong with the pattern, or the replacement, as they are typed; `nil` for nothing |
| `(structural-replace pattern replacement language [places] function)` | every match made the replacement, or the ones of `places`, in the tabs and on disk: `(:changes :files :skipped)` |
| `(git what arguments... function)` | the repository: see `crates/med/src/host.rs` |
| `(bindings table [keys])` | the keys that can come after `keys` in a mode's table or a panel's |
| `(commands)` | every command: `((:name :description :ex :keys :argument :engine)...)`, see [The keys being typed](#the-keys-being-typed) |
| `(tabs)` | every tab of the window: `((:pane :tab :shown :focused :path :file :scratch :terminal :panel :title :modified :used)...)`, see [The file being edited](#the-file-being-edited) |
| `(show-tab pane tab)` | makes a pane show one of its tabs, and gives it the keys; whether there is such a tab |
| `(after milliseconds function)` | a call that long from now, and a timer for `(cancel timer)` to call it off |
| `(add-hook name function)` | a call when something happens |

And it changes what is on disk. Each of these gives `nil` once it is
done, or else what went wrong, and a path that does not start at the top
is the project's:

| Function | Does |
| --- | --- |
| `(rename-file from to)` | moves a file or a directory, never into the place of another; the tabs that had it go with it, and the language servers that asked change what else is to change, as the lines that import it |
| `(copy-file from to [function])` | copies a file, or a directory with all in it, links as links, never into the place of another; given a function, in the background, and it gets what `copy-file` would give |
| `(delete-file path [forever])` | puts a file or a directory in the trash, or does away with it |
| `(make-dir path)` | a directory, and the ones it is in |
| `(make-file path)` | an empty file, never in the place of anything that is there |
| `(make-link target path [hard])` | a symbolic link at `path` to `target`, as written, or a hard one |
| `(set-file-mode path mode)` | permissions, as chmod: `493` or `"755"` |

Each window is one project. `:project dir` (`workspace.open_project`)
opens another in a window of its own, or brings up the window already on
it. A click on the title bar's directory (`workspace.switch_project`)
offers the other projects to switch to. `:q` on the last tab, `:qa`
(`workspace.quit_window`) and closing a window close only that one, and
`cmd-q` (`workspace.quit_all`) quits every window, keeping each one's session. Which panels are
up is each window's own; one the init file puts up is up in every window.
The projects
opened are listed in `projects` under `MED_STATE_DIR`. All windows share
one interpreter, so a program's names are the same in each: a program
that keeps something of a project's should keep it by `(project-root)`,
as `tree.mlisp` and `picker.mlisp` do. A command, a hook or a click runs
for the window it came from; a layout is told its window's project as
`:root`.

The hooks are `opened` (a window is up, and there is a project),
`files-changed` (a file was saved, the window came to the front, or
`workspace.sync` was run), `locations` (a list of places to choose
from, such as the references to a name, its implementations or the
symbols of the file; each place of a list that is kept for `]q` has an
`:index`, for `(location-go index)`), `locations-changed` (the list of
places is another one, or another of its places was gone to; no
arguments, `(locations)` has the list), `keys-pending` (below),
`terminal-exited` (see Terminals), `theme-changed` (see Layouts),
`panel-tab-closed` (see Panels in tabs), `window-blurred` and
`window-focused` (the window stopped being the one keys go to, or is
again: `auto-save.mlisp` saves the files on the first),
`git-mark-clicked` (the mark of git beside a line was clicked: the line,
from 1, the cursor put on it), and the ones about the file being edited
(further below).

### Code by its shape

`structural-search` and `structural-replace` find code by how it is
built and not by its text, as the structural search of IntelliJ IDEA
does. A pattern is code of the language with `$name$` where anything may
be: `$x$.unwrap()` is every call of `unwrap`, whatever it is called on.

- `$name*$` is any number of things side by side, none too, such as the
  arguments of a call: `go($args*$)`.
- `$_$` is anything, and is not kept.
- A name used twice is the same text both times: `$x$ == $x$`.
- Spaces, line breaks, comments and the commas between things do not
  count.
- A `$name$` is a whole part of the code, never a piece of a word or of
  a string.

The language is a name as `(buffer-language)` gives it, or `nil` for the
language of the tab up. Only the project's files of that language are
searched, and a file open in a tab is searched as it is there, changes
not yet written too. Each match is a place as `grep` gives it, with
where it ends, the text it is (`:match`), and what each name stands for
there (`:captures`, as `(:x "first()")`). A match can be in another one.
As with `grep`, a search waits a moment first, and only the last
`grep`, `workspace-symbols` or `structural-search` asked for is
answered.

A replacement is text with the pattern's names in it, each standing for
what was found there. Its lines after the first get the indent of the
line the match starts on. Given to `structural-search`, each place has
what it would be made as `:replacement`. A file open in a tab is changed
there and not written; the others are changed on disk, with no undo.
Given places that `structural-search` gave, `structural-replace` changes
only those, which is how a program asks about each one first. A match
that is in another one is left for the next replace.

Some matches are left as they are, and counted in `:skipped`: those in a
file that changes while the matches are being found, and those with a
comment in them that is in no `$name$`, which the replacement would
lose. `structural-search` gives such a match a `:replacement` of `nil`.

```lisp
(structural-search "$x$.unwrap()" 'rust 100
  (fn (places) (message (length places) " calls of unwrap")))
(structural-replace "$x$.unwrap()" "$x$?" 'rust
  (fn (done) (message (get done :changes) " changed")))
```

A pattern that is not code of the language, and a replacement with a name
the pattern does not have, are mistakes of the program, and stop it at
once; `structural-check` says what is wrong with them without stopping.
[`examples/structural.mlisp`](../examples/structural.mlisp) is a popup
made of these.

### The keys being typed

A program can follow a command as it is typed, to show what can come
next. The `keys-pending` hook is called whenever what the keys typed so
far wait for changes: with `nil` once they wait for nothing, and until
then with

| Name | Is |
| --- | --- |
| `:tables` | the key tables the next key is looked up in, the first to know it deciding: a tab's own and then its mode's, `("normal")` or `("listing.insert" "insert")`, or a panel's, `("plugins.installed" "plugins")` |
| `:keys` | the start of a binding typed so far, `"<Space>"`; `""` after a count or an operator, when any binding of the table can follow |
| `:typed` | every key of the command so far, `"2dg"` |
| `:awaiting` | `'register`, `'char`, `'text-object`, `'mark` or `'flash` when the next key is not looked up but taken as it is (after `"` or `ctrl-r`, `f` or `r` or `ctrl-v`, `di`, `m`, `s`) |

`(bindings table keys)` lists what can follow, in the order of the keys'
notation, each `(:key :keys :command :description :to :prefix)`: the key
(`"f"`) and all the keys with it (`"<Space>f"`), the command they are
bound to and what it says of itself (`nil` for the vim engine's own
commands, which have only their names), or else the keys they stand for
(`:to`), and whether longer bindings go on from there. With no keys it
lists the first key of every binding. The `app` table cannot be listed.

`(commands)` goes the other way, from the commands to their keys. It
lists every command: first those that `run` and the command line can
run, in the order of their names, then the vim engine's own. Each is
`(:name :description :ex :keys :argument :engine)`. `:ex` is the names
the command line knows the command by, the shortest first (`("w"
"write")`). `:keys` is every key bound to it, each `(:table "normal"
:keys "<Space>w")`, in the modes' tables, the tabs', the panels' and
`app`. `:argument` is `'file` or `'command` if the command line
completes an argument after it, as a file after `:e`, or else `nil`.
`:engine` is true for the vim engine's own commands, which only keys
run and which have no description. This is what `:help` shows, and
`picker.mlisp` lists it to run a command chosen by a few letters.

```lisp
(def timer nil)
(add-hook 'keys-pending
  (fn (pending)
    (cancel timer)                      ; nil is a timer that never was
    (when pending
      (set! timer (after 300 (fn () (message (get pending :typed) " …")))))))
```

## The file being edited

A program reads the file in the tab that is up, edits it, and marks it.
A place is a `(line column)`, both counted from 1; the end of a range is
the place just past it.

| Function | Gives, or does |
| --- | --- |
| `(cursor)`, `(set-cursor line column)` | where the cursor is; puts it elsewhere |
| `(language-at [line column])` | the language of the text at a place, or at the cursor, named as `(buffer-language)` names the file's. In a file with code of another language in it, that is the language of the code the place is in: `"rust"` in a block of Rust in a Markdown file, `"javascript"` in a `<script>` of an HTML file |
| `(mode)` | `'normal` `'insert` `'replace` `'visual` `'visual-line` `'visual-block` `'command` |
| `(selection)` | `(:start :end :text :kind)`, or `nil` |
| `(line-count)`, `(buffer-line n)` | how many lines; the text of one |
| `(modified?)` | whether it has changes that are not written |
| `(buffer-text [start end])` | all the text, or what is between two places |
| `(visible-lines)` | the first and the last line on screen |
| `(insert text)` | text at the cursor |
| `(edit start end text)` | text in place of what is between two places: one step to undo |
| `(feed-keys keys)` | types keys, as the keyboard would: `"ciwfoo<Esc>"` |
| `(diagnostics)` | the file's: `((:line :col :end-line :end-col :severity :message :source :code :href :tags :related)...)`. `:source` and `:code` are where it is from and what it is called there (`"rustc"`, `"E0308"`), `:href` a page that tells of it, each nil without; `:tags` has `unnecessary` and `deprecated`, where the server says so; `:related` is the other places it is about, each `(:path :line :col :text)` |
| `(all-diagnostics)` | every file's, as places: `((:path :file :line :col :text :severity :source :code)...)`. Those of a file in a tab are where they are in its text now, also after changes that are not written |
| `(decorate group decorations)` | the group's marks on the file, in place of the ones it had |
| `(buffer-hunks)` | the changes from HEAD that the marks beside the numbers show (with the `git-gutter` option): `((:kind :from :to :old-text)...)`, `:kind` being `added`, `modified` or `deleted`, the lines from `:from` up to but not `:to` (none for lines taken out, which were before `:from`), and `:old-text` the lines it took the place of |
| `(buffer-hunk [line])` | the one the line is marked for, the cursor's by default: one it is among the lines of, or lines taken out just above or below it; or nil |
| `(revert-hunk [line])` | puts the lines of that one back as they are at HEAD, one step to undo; whether there was one |

A decoration is a list of names and values. With `:line` it is a line's:
`:sign` puts a character beside the number, `:text` words after the end,
`:bg` a color behind it all. With `:start` and `:end` it is that text's,
which gets `:bg` and `:color`. `:color` is also the color of a sign or of
the words. Decorations stay on their text as lines come and go around
it.

```lisp
(decorate 'review
  (list (list :line 12 :sign "?" :color 'warning)
        (list :line 12 :text "is this still needed" :color 'muted-foreground)
        (list :start '(14 5) :end '(14 11) :bg 'warning)))
(decorate 'review nil)                  ; and none
```

And it is told what happens, with `add-hook`:

| Hook | When, and what the function is called with |
| --- | --- |
| `buffer-entered` | another file is the one being edited: its path, or `nil` |
| `buffer-changed` | its text changed |
| `buffer-written` | it was written: its path |
| `cursor-moved` | the cursor is somewhere else |
| `mode-changed` | the editor went into another mode: the mode |
| `diagnostics-changed` | a language server has news of a file: its path |

`(on-filetype types function)` is `buffer-entered` for files of some
types only: an extension or a language, as in [keys.md](keys.md).

`(defoperator name description function)` makes a key an operator of the
program's: the function is called with the two places the text is
between and `'chars` or `'lines`, for `edit` and the others above. And a
command reads the lines of its range, `:2,4user.note`, as
`command-range`. Both are in [keys.md](keys.md) too.

[`examples/todo.mlisp`](../examples/todo.mlisp) is a short program made of
these: it reads the text once it has changed, puts a sign on the lines
that say TODO, and has two commands that move the cursor.

A program can also have a tab of text that is no file, by a name of its
own:

```lisp
(open-scratch "notes")                       ; go to it, or make it
(open-scratch "notes" "one\ntwo")            ; with this text, as written
(open-scratch "notes" nil (fn (text) (message (length (lines text)) " lines")))
(scratch-name)                               ; "notes" while it is up, else nil
(rename-scratch "memo")                      ; the tab up is "memo" now, where it was, text and all
(forget-undo)                                ; nothing in the tab up to undo, as for another text
(panes)                                      ; ((:focused true :scratch "notes" :path nil :terminal nil :panel nil)...)
(scratch-tabs)                               ; every such tab, shown or not: ((:name "notes" :modified false :text "one\ntwo\n")...)
(tabs)                                       ; every tab of any kind: ((:pane 0 :tab 0 :shown true :focused true :scratch "notes" :title "notes" :used 0 ...)...)
(show-tab 1 0)                               ; the second pane shows its first tab, and has the keys
(with-pane 1 (fn () (scratch-name)))         ; in the second pane, the keys staying
```

Given a function, `:w` calls it with the text, as a command
(`command-bang` is there for `:w!`), and the text stays unsaved until the program gives the tab
its text again. Without one, there is nothing in the tab to lose and
nowhere to write it. `(current-file)` is `nil` there, and `:w name`
makes the tab a file, without the tab's own keys. [`examples/dired.mlisp`](../examples/dired.mlisp) lists a directory in
one, does what Emacs's dired does to the files, and renames them with
what is written.

A tab is in one pane, so that a file has one buffer: opening a tab that
another pane has (`open-scratch`, `open-file`, `:e`) brings it over, and
that pane shows the tab before it. `(panes)` says what each pane shows,
from the top left, and `(with-pane n f)` calls `f` with the `n`th of them
(from 0) as the one being edited, the keys staying where they are: dired
reads every listing up again with it. What `f` changes there is not
told to the hooks: a `cursor-moved` hook can draw in another pane
without setting itself off again.

`(tabs)` lists every tab of the window, pane by pane from the top left,
each `(:pane :tab :shown :focused :path :file :scratch :terminal :panel
:title :modified :used)`. `:pane` is the number of its pane, as
`with-pane` counts them, and `:tab` its number in that pane, both from 0.
`:shown` is whether its pane shows it, and `:focused` whether it is the
tab being edited. `:path` is the whole path of its file and `:file` the
path from the project's root; `:scratch`, `:terminal` and `:panel` are as
in `(panes)`. `:title` is what the tab is called. `:used` puts the tabs
in the order they last had the keys: 0 for the tab being edited, 1 for
the tab before it, and so on. The tabs that never had the keys come
after the others, in the order of the tabs. A tab that a program shows
inside `with-pane` is not counted as used. The order is not kept in the
session. `(show-tab pane tab)` makes that pane show that tab, by the
same numbers, and gives it the keys; it gives `false` if there is no
such tab.

### A layout as text

A layout can also be the text of a program's tab (`open-scratch`), laid
out on the tab's cells as a terminal program draws its screen. The
cursor moves over it, `/` finds in it and `y` copies it as any text.

| Function | Does, or gives |
| --- | --- |
| `(render-view layout)` | shows `layout` as the text of the tab up, which must be a program's; nil |
| `(view-item)` | what the box at the cursor stands for, its `:item`, or nil |
| `(view-items from to)` | what the boxes on the lines from one place to another stand for, in the column the cursor is in |
| `(view-place key)` | where the box with that `:key` starts, `(line column)` from 1, or nil if there is none: for `set-cursor` |
| `(view-size)` | `(columns lines)` the tab up has room for, or nil if that is not known yet |
| `(highlight text language)` | the colors of the text's syntax, for `:spans`: a list for each of its lines; the language is a name or a file's path to tell it by; nil if med has no grammar for it |
| `(diff-words old new)` | what of a line was changed into another: `(olds news)`, the chars of each that are not in the other, as lists of `(start end)` |
| `(conflict-lines text ours theirs)` | for each line of a text with conflicts, the line of each side's file to show beside it, past what either side changed without a conflict: `(ours theirs)`, two lists of lines from 1, as long as the text |
| `(conflicts text [ours theirs])` | the blocks of conflicting lines git left in a text: `((:start :base :middle :end :ours-label :theirs-label :ours :theirs)...)`, the lines of the markers from 1 (`:base` nil with no `\|\|\|\|\|\|\|`), what git wrote after `<<<<<<<` and `>>>>>>>`, and given the file as each side has it, where the block's side is in it, `(start end)` from 1, the end past the last line |

```lisp
(open-scratch "log")
(render-view
  (col
    (row :justify 'between (text "Commits" :color 'info) (text "enter show"))
    (grid :columns (list 8 '(grow 1) 'auto 'auto) :gap 1
      (map (fn (c)
             (grid-row :item c
               (text (get c :hash) :color 'warning)
               (text (get c :subject) :truncate true)
               (text (get c :author))
               (text (get c :date) :color 'muted-foreground)))
           commits))))
```

The layout is written as a panel's, with these differences:

- Widths, heights, padding and gaps are in cells, not pixels: a cell
  is as wide as a letter, and a char of Chinese, Japanese or Korean
  takes two. Borders are lines of `─│┌┐└┘`.
- A grid's `:columns` says how wide each column is: a number of cells,
  `'auto` (as wide as the widest of what is in it), or `'(grow n)` (`n`
  shares of the room left over; `'grow` is one share).
- Text wraps between words, unless it is `:clip` (cut at the edge of
  its box), `:nowrap` (on one line however long, past the right edge of
  the tab if it must: for code, last on its line) or `:truncate`, which
  gives up its room before anything else does. A tab goes on to the next
  fourth cell.
- `:spans` on a text colors parts of it: a list of `(start end color
  [bg])`, in chars from 0, the end not in it. Where spans are over one
  another, the last that gives a color wins, and the color behind it
  likewise; `nil` leaves the text's own. A diff can so be in the colors
  of its syntax (`highlight`) with the words a change took
  (`diff-words`) brighter behind them. The tab is as wide as it is on screen, and the layout is
  laid out again when that changes.
- `:item` on a box says what it stands for, for `view-item` and
  `view-items`; on a `grid-row`, the whole row stands for it, the gaps
  too. Drawn again, the cursor stays on the box with the same `:key`
  (its `:item`, if it has none), as far into it as it was.
- `rows` is every row, one under another. Inputs, pictures and the caret
  are empty boxes, and `markdown` is its text as written. Sizes of text,
  `bold`, `rounded` and what the pointer does are left out.

The colors are decorations of the group `render-view`, apart from the
program's own. Each char is drawn on its cells, a wide one in the middle
of its two, so that columns stay in line whatever the font. In a panel,
a grid's columns are as wide as what is in them: its `:columns` counts
only in a tab. `open-scratch` with text of its own makes the tab the
program's text again.

## Terminals

A program can start a program of its own in a terminal, in a pane split
off below that gets the keys, and talk to it. A terminal is known by a
number:

| Function | Does, or gives |
| --- | --- |
| `(open-terminal [command [dir]] [:split 'down\|'right\|nil])` | a new terminal running `command` (with the shell, `$SHELL -c`), or the shell, in `dir` or the project's root, in the project's environment: its number. It opens in a pane split off from the one being edited, or as a tab of it for a `:split` of `nil`; without `:split`, where the option `terminal-split` says. With neither command nor dir, the terminal still running, if there is one |
| `(terminals)` | every terminal, from the top left pane: `((:id :title :command :running :exit)...)`, `:command` `nil` for the shell, `:exit` its exit code once it is done, `nil` until then or if it was killed |
| `(terminal-send id text)` | `text` to the program, as if typed (`"\r"` is enter); `false` if the program is done |
| `(terminal-keys id keys)` | keys to the program, as `bind` writes them: `"<C-c>"`, `"q<CR>"`; `false` if the program is done |
| `(terminal-text id)` | what went by and what is on its screen, as text, a line for each row |
| `(close-terminal id)` | closes its tab, hanging up on the program; `false` if there is no such terminal |

The `terminal-exited` hook is called with a terminal's number and its
exit code (`nil` if the program was killed) once its program is done.
`(panes)` gives the number of the terminal a pane shows as `:terminal`.

A `:make` of a sort: the build in a terminal of its own, the one before
closed, the keys going back to the file, and a word when it is done.

```lisp
(def make-terminal nil)
(defcommand "user.make" "Build the project in a terminal of its own"
  (fn ()
    (when make-terminal (close-terminal make-terminal))
    (set! make-terminal (open-terminal "cargo build" nil :split 'down))
    (run "workspace.prev_pane")))
(add-hook 'terminal-exited
  (fn (id code)
    (when (= id make-terminal)
      (message (if (= code 0) "Built" (str "The build failed: " code))))))
(bind 'normal "<Space>b" "user.make")
```

## Scripting language

`med-lisp` is a small Lisp, the language of the init file and of `:eval`.
A program can change keys and options, define commands and panels (all
above), `(load "file")` another program, and say something with
`(message ...)`. One interpreter serves the whole session, so what
`init.mlisp` defines can be used from `:eval`. A program that never ends is stopped after ten million
steps rather than left to hang the window.

`load` looks for a relative path beside the file that loads it, and
takes `~/` to be the home directory. It can also take a file from
GitHub:

```lisp
(load "gh:owner/repo/lib/tree.mlisp@v1")  ; at a tag, branch or commit
(load "gh:owner/repo/init.mlisp")         ; the default branch
```

The file is downloaded with `curl` the first time and kept
under `github/` in med's state directory (`$MED_STATE_DIR`, else
`$XDG_STATE_HOME/med`, else `~/.local/state/med`). After that it
is read from there, with no network. A relative `load` inside it takes
the file from the same repository at the same ref. To download a file
again, and every file it loads from GitHub, add `:fetch`, for example
`:eval (load "gh:owner/repo/init.mlisp" :fetch)`. Only public
repositories work.

An error inside a loaded file stops that file, not the one that loads
it: the error is shown as a message, with the file and the line, and
`load` gives `nil`. So one broken program does not keep the rest of
`init.mlisp` from running. A file that cannot be found or read is still
an error where `load` is called.

### Modules

A program can keep its names to itself: a file that starts with
`module` is a module, and the names it defines are its own. Another
program reaches only what it exports, as `module/name`:

```lisp
; which-key.mlisp
(module which-key :export (help-key delay))

(def delay 300)                       ; which-key's delay, no one else's
(defn table-rows (table) ...)         ; not exported: no one else sees it
(defn help-key (table keys) ...)
```

```lisp
; init.mlisp
(load "which-key.mlisp")
(which-key/help-key 'oil "g?")
(set! which-key/delay 500)            ; what it exports can be set
(import which-key :as wk)             ; wk/help-key
(import which-key :only (help-key))   ; help-key, as it is
```

- `module` is the first form of its file, or it is a mistake. What comes
  after it in the file is the module's. Its options are `:export`, the
  names others may reach, and `:description`, `:requires` and `:med`,
  which say what the module is; none of them is evaluated.
- A file with no `module` is part of the module of whatever loads it, so
  a module can be split into files that `load` each other. The init file
  and `:eval` are in the module `user`, as is every program that
  declares none: such programs share their names, as before.
- A name is looked up in the function or `let` it is in, then in the
  module (what it defines, then what it imported with `:only`), then in
  `core`: the functions of the language and of the editor. A module can
  `def` a name of `core`'s for itself alone; `core/str` is still the
  original. `set!` cannot change one of `core`'s.
- A function looks names up in the module it was written in, whoever
  calls it: a hook, a command, a click or another module. One kept from
  before the init file ran again (what `:w` does in a program's tab)
  finds its module by name; if the module is no longer loaded, calling
  the function says so.
- A file that is loaded again declares its module again, and defines
  what it defines anew. Another file cannot declare a module of the same
  name.
- `(in-module name)` at the top level puts what comes after it, to the
  end of what is being evaluated, in that module, where all its names
  can be seen: for looking into a module with `:eval`.

### Plugins

A plugin is a directory of programs that the init file loads with
`use`, from this computer or from GitHub, and that `:plugin.install`
installs and `:plugin.update` updates: see [Plugins](plugins.md).

The language itself can be tried without the editor:

```sh
cargo run -p med-lisp --example repl
```

```lisp
(defn leader-key (key command)       ; lexical scope
  (bind (str "<Space>" key) command))
(map (fn (n) (* n n)) '(1 2 3))      ; => (1 4 9)
```

Forms: `quote if def defn fn let do set! and or cond when unless while
module import in-module`.
`nil` (also the empty list) and `false` are the only values that do not
hold. A call in tail position takes no stack. Errors carry the line and
column of the form they happened in and of the forms around it. Functions are listed in `crates/med-lisp/src/builtins.rs`;
there are no macros yet.
