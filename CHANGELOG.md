# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.2.16](https://github.com/iceice666/med/compare/v0.2.15...v0.2.16) - 2026-12-18

### Added

- *(med/syntax)* find code in more languages
- *(med/syntax)* use the trees of code in code
- *(med/syntax)* highlight code in code
- *(med/syntax)* highlight code of other languages
- *(med/vim)* break lines again with gq and gw
- *(med/vim)* give ex ranges and operators to the host
- *(med/vim)* add :g, :normal, :m, :t, :j, :pu and :sort
- *(med/vim)* add replace mode, ctrl-a, gn and &
- *(med/vim)* add insert keys, registers and marks
- *(med/titlebar)* list the branches in the picker
- *(med/picker)* list the tabs, the one used last first
- *(med/picker)* list every command, to run one
- *(med/picker)* match rows by letters, and go back
- *(med/make)* add a :make that lists what a build says
- *(med/places)* let programs keep lists of places
- *(med/picker)* let programs add sources to the picker
- *(med/places)* move listed places with their text
- *(med/places)* keep lists of places to step through

### Fixed

- *(med/search)* give grep's hits in name order
- *(med/editor)* keep code action titles on one line
- *(med/editor)* scroll right to text after line ends
- *(med/syntax)* give c++ and tsx all their colors
- *(med/syntax)* do not read lisp blocks as mlisp
- *(med/editor)* give the key after ctrl-r to the engine
- *(med/picker)* put rows named as typed first
- *(med/lsp)* list a tab's diagnostics where they are
- *(med/places)* say a place by its line in the tab

### Other

- *(med/syntax)* keep layers through edits

## [0.2.15](https://github.com/iceice666/med/compare/v0.2.14...v0.2.15) - 2026-12-16

### Added

- *(med/panels)* tell what drawing each panel cost
- *(med-lisp)* count a call's steps and time the interpreter

### Fixed

- *(med/editor)* stop scrolling right past the text
- *(med/lsp)* ask only code action servers on save
- *(med/lsp)* ask only formatting servers to format

### Other

- *(repo/plans)* drop the lisp plan, which is done
- *(repo/plans)* say which Lisp the panel numbers count
- *(med/examples)* stop walking lists from the start in loops
- *(med-lisp)* keep an error in a box
- *(med-lisp)* hash names cheaply and split module/name once
- *(med-lisp)* stop copying a call's arguments
- *(med-lisp)* pin what calls, builtins and module names do now

## [0.2.14](https://github.com/iceice666/med/compare/v0.2.13...v0.2.14) - 2026-12-16

### Added

- *(med/git)* merge a file with conflicts in three panes
- *(med/git)* let programs read a file's conflicts
- *(med/hooks)* tell programs when a file is written
- *(med/git)* show the commits as a log with a graph
- *(med/git)* let programs read the log graph and a commit's files
- *(med/git)* commit from a tree of changes with boxes
- *(med/git)* let programs read a file's changes as one diff
- *(med/git)* show, stage and put back a change in a file
- *(med/git)* let programs show and put back changes in a file
- *(med-git/hunks)* tell the lines a change replaced
- *(med/git)* show diffs side by side
- *(med/view)* color parts of a text by syntax and change
- *(med/git)* show what the cursor is on in a pane beside the tab
- *(med/git)* lay the git tab and blame out as a view
- *(med/view)* show a program's layout as a tab's text
- *(med/editor)* mark spaces, tabs and other blanks
- *(med/images)* move a zoomed picture by keys and mouse
- *(med/panel)* move boxes, and tell of scrolls and drags
- *(med-core/edit)* map places through an edit
- *(med-git/conflicts)* find conflict blocks and their sides
- *(med-git/log)* read the log with parents and a graph
- *(med-git/changes)* read a file's changes as one diff
- *(med-git/diff)* tell the words a line changed
- *(med-layout/engine)* lay boxes out on character cells

### Fixed

- *(med/panes)* keep with-pane's changes from the hooks
- *(med/editor)* show a completion's doc over the line, not beside the list
- *(med/terminal)* read what a program wrote before it exited ([#17](https://github.com/iceice666/med/pull/17))

### Other

- *(med/lsp)* retry ssr on content modified
- *(med/editor)* use the buffer's edit map
- *(repo/plans)* drop the plans that are done
- *(med/git)* find the stash's line again each time
- *(med-vim/marks)* use the buffer's edit map

## [0.2.13](https://github.com/iceice666/med/compare/v0.2.12...v0.2.13) - 2026-12-15

### Added

- *(med/auto-save)* save files on leaving the window, by a plugin
- *(med/crash)* keep a log of a panic and say it next time
- *(med/recovery)* say what was left and keep the session as it goes
- *(med/recovery)* keep unsaved changes for a crash
- *(med/save)* write files whole, not over changes
- *(med/git)* redo the git plugin as a tab of text
- *(med/lsp)* replace code by a rule of rust-analyzer
- *(med/lsp)* ask rust-analyzer and clangd their own
- *(med/lsp)* ask servers for nine more things
- *(med/lsp)* fill in rename, hints and lenses
- *(med/lsp)* answer what a server asks
- *(med/lsp)* ask servers for diagnostics
- *(med/lsp)* detail diagnostics, resolve actions
- *(med/lsp)* cancel, shut down, log, watch files
- *(med/lsp)* show what a server adds to a label
- *(med/lsp)* import what a completion names

### Fixed

- *(med/images)* read the size of an SVG picture

## [0.2.12](https://github.com/iceice666/med/compare/v0.2.11...v0.2.12) - 2026-12-12

### Added

- *(med/syntax)* highlight 16 more languages
- *(med/script)* run scripts by file type with on-filetype

### Fixed

- *(med/structural)* read match arms as Rust patterns

## [0.2.11](https://github.com/iceice666/med/compare/v0.2.10...v0.2.11) - 2026-12-10

### Added

- *(med/panes)* move tabs between panes and resize panes
- *(med/terminal)* open terminals as tabs with terminal-split
- *(med/cmdline)* run a shell command into a tab with :!

### Fixed

- *(med/instance)* keep another med's socket on quit on Linux

### Other

- *(med/lsp)* skip outgoing calls before clangd 20
- *(repo/ci)* run the language-server tests on CI instead of skipping them

## [0.2.10](https://github.com/iceice666/med/compare/v0.2.9...v0.2.10) - 2026-12-09

### Added

- *(med/cli)* print shell completions with med completions
- *(med/cli)* edit what stdin gives with med -
- *(med/cli)* leave the terminal and wait with -w
- *(med/cli)* open files in the med already running
- *(med/cli)* add doctor, plugin, config and install-cli
- *(med/cmdline)* complete ~/ paths with tab
- *(med/cli)* open files at a line and run -c commands
- *(med/cli)* parse the command line with clap
- *(med)* link med onto PATH with :install_cli

### Other

- *(med/packaging)* carry the shell completions in the packages

## [0.2.9](https://github.com/iceice666/med/compare/v0.2.8...v0.2.9) - 2026-12-07

### Added

- *(med)* print the version with --version

## [0.2.8](https://github.com/iceice666/med/compare/v0.2.7...v0.2.8) - 2026-12-07

### Added

- *(med/examples)* add a picture viewer plugin
- *(med/workspace)* let programs open files by extension
- *(med/panel)* keep each panel's images its own
- *(med/panel)* draw images in panels
- *(med/preview)* fetch images on the web with curl
- *(med/preview)* draw images beside a Markdown file
- *(med/git)* open commits in tabs to compare them
- *(med/panel)* take :split nil as no split
- *(med/panel)* open the command line from panels
- *(med/panel)* tell programs when a panel tab closes
- *(med/panel)* give panel tabs the keys
- *(med/panel)* open panels in tabs of the panes

### Fixed

- *(med/panel)* let key sequences past an input method

### Other

- Merge branch 'claude/relaxed-shaw-0370a1'
- *(med/panel)* document panels in tabs

## [0.2.7](https://github.com/iceice666/med/compare/v0.2.6...v0.2.7) - 2026-12-06

### Added

- *(med/config)* plugins put off until a command, keys or a language needs them
- *(med/config)* a plugins screen, and plugins found on GitHub
- *(med/config)* plugin.check lists what is wrong with the plugins
- *(med/config)* med's examples as plugins
- *(med/config)* plugins that need other plugins
- *(med/config)* sync, update and take away plugins
- *(med/config)* install plugins from GitHub
- *(med/config)* use plugins from local directories
- *(med/config)* show where commands and keys came from
- *(med/config)* keep a load error inside its file
- *(med/lisp)* add modules
- *(med/config)* forget what programs did on reload
- *(med/examples)* list directories in place in dired
- *(med/lisp)* add rename-scratch and forget-undo
- *(med/git)* log and diff between two commits
- *(med/git)* keep repositories as a store of commits
- *(med/lisp)* read a module form without running it

### Fixed

- *(med/config)* what stands in for a plugin put off goes once it is loaded

## [0.2.6](https://github.com/iceice666/med/compare/v0.2.5...v0.2.6) - 2026-11-17

### Added

- *(med/theme)* name the last colors the editor worked out itself
- *(med/theme)* name the editor's and terminal's own colors
- *(med/theme)* let programs read and set the theme's colors
- *(med/theme)* add ui-font-size and size the preview by font-size
- *(med/config)* download the default config from GitHub
- *(med/cmdline)* list the matches tab goes through

### Other

- *(med/packaging)* depend on curl in the deb

## [0.2.5](https://github.com/iceice666/med/compare/v0.2.4...v0.2.5) - 2026-11-17

### Added

- *(med/lisp)* load files from GitHub
- *(med/examples)* list a typed path in dired
- *(med/examples)* add a structural search popup
- *(med/lisp)* find and replace code by its shape
- *(med/editor)* use the font options in hover popups
- *(med/editor)* use the font options in popups and panels
- *(med/editor)* add font options
- *(med/vim)* act on whole closed folds by lines
- *(med/editor)* fold by the syntax tree
- *(med/workspace)* add three tab commands
- *(med/examples)* make an empty file in dired

### Other

- *(med/workspace)* call what a pane shows a tab
- *(med/packaging)* redraw the icon to spell med

## [0.2.4](https://github.com/iceice666/med/compare/v0.2.3...v0.2.4) - 2026-11-16

### Added

- *(med/editor)* go through the places of a snippet
- *(med/lsp)* run the lenses of a file
- *(med/lsp)* draw tokens as the language server sees them

### Fixed

- *(med/workspace)* remember projects for the picker

## [0.2.3](https://github.com/iceice666/med/compare/v0.2.2...v0.2.3) - 2026-11-16

### Added

- *(med/lsp)* take completions written as snippets
- *(med/lsp)* add symbol search, highlights, call lists
- *(med/lsp)* add type definition, implementation, symbols
- *(med/editor)* jump between changes with ]h and [h
- *(med/editor)* mark changes from HEAD in the gutter

## [0.2.2](https://github.com/iceice666/med/compare/v0.2.1...v0.2.2) - 2026-11-16

### Fixed

- *(med/workspace)* make :qa close only its window

### Other

- *(med/packaging)* ship third-party licences

## [0.2.1](https://github.com/iceice666/med/compare/v0.2.0...v0.2.1) - 2026-11-16

### Added

- *(med/lsp)* show the hover of every server
- *(med/lsp)* merge completions from every server
- *(med/lsp)* go to the declaration of a symbol
- *(med/workspace)* switch project from the title bar
- *(med/editor)* add sticky scroll
- *(med/workspace)* open each project in its own window

### Fixed

- *(med/workspace)* run the empty tab's commands once

## [0.2.0](https://github.com/iceice666/med/compare/v0.1.1...v0.2.0) - 2026-11-16

### Added

- *(med/panel)* let a program's bar draw the : cursor
- *(med/lsp)* set up language servers from the init file
- *(med/workspace)* say in a popup how to get keys
- *(med/editor)* draw indent guides
- *(med/editor)* show inlay hints
- *(med/editor)* add a theme option
- *(med-vim/motion)* move by rows of the screen with gj and gk
- *(med/editor)* add a wrap option
- *(med/editor)* keep undo history across runs
- *(med/editor)* add cursor-line and color-column options
- *(med/editor)* add a scroll-off option
- *(med/editor)* let a tab have options of its own
- *(med/editor)* add a relative-number option
- *(med/workspace)* restore a project's session
- *(med/editor)* add a tab-width option
- *(med/syntax)* highlight med-lisp files
- *(med/examples)* [**breaking**] name med-lisp files .mlisp
- *(med/examples)* edit directories as oil.nvim does
- *(med/script)* make empty files and read every scratch tab
- *(med/examples)* hide the file tree until asked for
- *(med/examples)* list a table's keys at once on ?
- *(med/script)* drive terminals from programs
- *(med/workspace)* open a terminal in a pane
- *(med-term/terminal)* run programs on a pty

### Fixed

- *(med/editor)* compose with the input method on the : line
- *(med/app)* let tab reach the editor in a window
- *(med-vim/visual)* keep gv on the lines edits moved
- *(med/vim)* match * and # in any case

## [0.1.1](https://github.com/iceice666/med/compare/v0.1.0...v0.1.1) - 2026-11-16

### Added

- *(med/workspace)* preview Markdown in a split pane
- *(med/panel)* render Markdown in panel layouts
- *(med/examples)* offer the next pane's listing in dired
- *(med/workspace)* split the window into panes
- *(med/cmdline)* move the cursor and recall history
- *(med/examples)* read Tsoding's feeds in a hidden newsticker
- *(med/env)* run servers in the project environment
- *(med/completion)* rank completions with frizbee
- *(med/cmdline)* complete the command line with tab

### Fixed

- *(med/app)* start from the launch dir in an AppImage
- *(med/app)* open home instead of / from Finder

### Other

- *(med/readme)* move the reference into docs

## [0.1.0](https://github.com/iceice666/med/releases/tag/v0.1.0) - 2026-11-15

### Added

- *(med/examples)* switch branches from the title bar
- *(med/workspace)* open an empty buffer with no file
- *(med/examples)* make the listing a full dired
- *(med/host)* add file, process and regex natives
- *(med/help)* add :help for commands
- *(med/panel)* let programs draw the status and title bars
- *(med/examples)* give listings keys of their own
- *(med/script)* give tabs keys of their own
- *(med/examples)* edit directories as text
- *(med/script)* add scratch tabs and file operations
- *(med/keys)* move every key binding into examples
- *(med/vim)* add the rest of flash
- *(med/vim)* jump to text on screen by label
- *(med/examples)* add signs on todo lines
- *(med/script)* let programs read and edit the file
- *(med/lsp)* add rename, code actions, formatting
- *(med/vim)* add marks, macros, blocks, surround
- *(med/examples)* add a which-key panel
- *(med/script)* let programs follow keys being typed
- *(med/panel)* add panels at the bottom of the window
- *(med/panel)* move built-in panels to lisp
- *(med/panel)* let scripts define sidebars and popups
- *(med/panel)* write panel layouts in lisp
- *(med/script)* script the editor in lisp
- *(med/panel)* draw the file tree from a layout file
- *(med/keymap)* bind keys to named commands
- *(med/app)* add gpui editor application

### Fixed

- *(med/app)* keep status message until next key

### Other

- *(med/packaging)* package med for macOS and Linux
