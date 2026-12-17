English | [繁體中文](README.zh-TW.md)

# med

**M**y **ED**itor: a modal (vim-style) code editor built on
[GPUI](https://www.gpui.rs/), the UI framework behind Zed.

- Its own editing core: a rope buffer with grouped undo (`med-core`) and a
  vim engine that runs without a UI (`med-vim`)
- Tree-sitter highlighting for ~35 languages, plus text objects and motions
  that follow the syntax tree (functions, types, arguments, comments).
  Code of another language in a file is read as that language: the
  blocks of a Markdown file, the `<script>` of an HTML or Svelte file,
  the shell scripts of a Nix file
- LSP: diagnostics, completion, hover, signature help, go to definition,
  declaration, type definition and implementation, references (kept as
  a list to go through, as vim's quickfix list), the
  places of the name under the cursor, call hierarchy, document and
  project symbols, semantic tokens, code lenses, snippets with places to
  go through, rename, code actions, formatting; servers, their settings
  and several to a file set up from the init file
- No built-in keys. The vim layout, an oil.nvim-style directory editor,
  the fuzzy finder, git as a tab of text and which-key are Lisp
  programs in
  [`examples/`](examples) that you load, change or replace

## Install

Each [release](https://github.com/iceice666/med/releases) has a `.dmg` and a
zipped `med.app` for macOS on Apple silicon, and a `.deb` and an `.AppImage`
for Linux on x86_64 and arm64.

On macOS, Homebrew installs it, puts `med` on the PATH and adds its shell
completions (from the release after v0.2.9 on):

```sh
brew install --cask iceice666/tap/med
```

The macOS app is not signed by an Apple developer, so macOS reports a
downloaded copy as "damaged". After moving it to Applications, clear the
quarantine flag once (the cask does this itself):

```sh
xattr -dr com.apple.quarantine /Applications/med.app
```

## Build and run

The flake provides a recent enough rustc and rust-analyzer. macOS needs full
Xcode for the Metal shader compiler.

```sh
nix develop            # or: direnv allow
cargo run -p med -- path/to/project
cargo test --workspace
```

`scripts/bundle.sh [debug|release]` wraps the binary in a `med.app`.

`.github/workflows/ci.yml` checks each pull request on Linux and macOS.
Before you send one, run the same checks:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The language-server tests are skipped when `clangd` or `python3` is not on
`PATH`. CI sets `MED_TEST_REQUIRE_TOOLS=1`, which makes a missing program a
failure instead.

### The command line

`:install_cli` (in med) puts `med` on the shell's PATH: med.app, an
AppImage or a build of your own alike. Then:

```sh
med                       # the current directory, or a project: med dir
med src/main.rs:12        # a file, at a line (or +12, or :12:5)
med -c vs a.rs b.rs       # and an ex command once they are open
git diff | med -          # what stdin gives, in a tab of no file
export EDITOR="med -w"    # exits once the files are closed, for git
med doctor                # what med finds: config, plugins, servers
med completions zsh       # the shell completions (or bash, fish)
```

With a med running, `med` sends it the files and exits: one med has a
window for each project. With none, it starts one that leaves the
terminal (`--foreground` keeps it there), and `-n` starts a med of its
own. [The command line](docs/cli.md) has all of it: positions, waiting,
stdin, the commands with no window (`doctor`, `plugin`, `config`,
`install-cli`, `completions`), the options and the environment
variables (`MED_CONFIG_DIR`, `MED_STATE_DIR`, `MED_FONT`, …).

### Sessions

Started with no file named (`med` or `med dir`), med opens what the project
had open when it last quit there: the panes as they were split, the files in
each and where the cursor was. Files no longer on disk are left out, and
terminals and the texts of programs are never kept. Started with files
(or with `-`), med opens only those, and quitting leaves the project's
session as it was; `:mksession` (`:mks`) keeps what is open now either
way. Sessions are kept in `sessions/` under `MED_STATE_DIR`, one file per
project, a moment after what is open changes as well as on quitting;
`MED_NO_SESSION` turns them off.

### When med stops

Writing a file, med writes all of it or none, so a file is not left cut
short: it writes the file beside it and puts it in its place. A file
with more than one name (a hard link), and one in a folder med cannot
make files in, are written in place, as before. Unsaved changes are kept on disk as you type, so if med stops
without saving them, they come back when the file is opened again, and
the session has the tabs that were open
([Keys](docs/keys.md#keys) says how, and how to turn it off). If med
stops on a bug, what it said is kept in `crash/` under `MED_STATE_DIR`,
the last ten, and the next med says where: worth putting in an issue.

Each window is one project. `:project dir` opens another in a window of
its own, and with `picker.mlisp`, `space p` lists the projects opened
before, as does a click on the directory in the title bar. `:q` on the
last tab, or `:qa` on any, closes that window only; `cmd-q` quits them all.

### Project environment

Language servers (rust-analyzer, clangd, gopls, pyright, …, found on the
project's `PATH`) and programs started with `spawn` run in the project's
environment. Started from a terminal, med keeps the environment it has;
started from Finder, the Dock or a desktop launcher, it takes your login
shell's (`$SHELL -l -i`). Either way, if direnv is installed,
`direnv export json` goes on top, which also covers devbox and nix-direnv
flakes. med never runs `direnv allow` itself; after allowing or editing
`.envrc`, `:workspace.reload_env` reloads the environment and restarts the
language servers. `MED_NO_PROJECT_ENV` or `(set-option 'project-env false)`
turns this off.

## Getting started

With no init file, no key is bound except `:`. Run
`:install_default_config` to write an init file that uses the programs of
[`examples/`](examples), each a plugin (`!` overwrites existing files);
`:plugin.install` lists them and `:plugin.install!` installs them from
GitHub, at the tag of the running version (`:install_default_config main`
for the latest). It needs the network, `curl` and `git`. Or use them yourself:

```lisp
; ~/.config/med/init.mlisp
(use "med:init")   ; everything, or pick ones:
(use "med:vim")
(use "med:keys")
```

With `MED_EXAMPLES_DIR=/path/to/med/examples`, `med:` plugins are taken
from a checkout as they are, not installed.

| File | What it adds |
| --- | --- |
| `vim.mlisp` | vim keys in every mode, plus nvim-surround-style `ys` / `ds` / `cs` |
| `keys.mlisp` | LSP keys (`gd`, `gr`, `K`), the list of places (`]q`, `[q`), tabs, panes, flash-style jumps, `space` leader keys, `⌘` shortcuts |
| `oil.mlisp` | directories as buffers to edit, as oil.nvim (`space e`, `space -`) |
| `picker.mlisp` | fuzzy file finder, project search, project symbols, recent projects, the list of places, every command and the tabs (`space f`, `space /`, `space S`, `space p`, `space x`, `space :`, `space ,`); other programs add what it picks from |
| `structural.mlisp` | structural search and replace, as IntelliJ IDEA has it: code found by its shape (`space R`) |
| `git.mlisp` | the repository as a tab of text, a key for each thing to do (`space g`) |
| `plugins.mlisp` | a screen to see, update and find plugins (`space P`) |
| `which-key.mlisp` | the keys that can come next, after a pause |
| `todo.mlisp` | signs on TODO/FIXME/NOTE lines, `]T` / `[T` |
| `tree.mlisp` | a file tree in a sidebar (`space e`, `⌘B`); not loaded by `init.mlisp` |
| `dired.mlisp` | Emacs-style dired and wdired (`space -`); not loaded by `init.mlisp` |
| `statusline.mlisp`, `titlebar.mlisp` | the status and title bars as editable layouts |
| `rss.mlisp` | a feed reader (`:newsticker`); not loaded by `init.mlisp` |
| `images.mlisp` | the project's pictures in a sidebar, and a tab to look at each (`space i`); not loaded by `init.mlisp` |
| `auto-save.mlisp` | save the files with changes on leaving the window; not loaded by `init.mlisp` |
| `make.mlisp` | `:make` builds the project and lists the places the build names, to go through with `]q`; not loaded by `init.mlisp` |

`:help` (`:h`) describes any command and lists the keys bound to it.

## Configuration

Everything the editor does is a named command, and keys are bound to names
in the init file (`<config>/init.mlisp`) or with `:eval`:

```lisp
(bind 'normal "<Space>n" "workspace.next_tab")
(bind 'insert "jk" "insert.escape")
(set-option 'font-size 16)

(defcommand "user.save-and-close" "Write the file, then close its tab"
  (fn ()
    (run "workspace.save")
    (run "workspace.close_tab")))
(bind 'normal "<Space>x" "user.save-and-close")
```

Programs can also add panels, read and edit the buffer, decorate lines and
react to hooks. The reference is in `docs/`:

- [Keys and commands](docs/keys.md): the default keys, key tables, `bind`,
  `defcommand`, options, language servers (`lsp-server`, `deflanguage`)
- [The example programs](docs/examples.md): oil, the tree, picker, git
  screen, which-key and dired in detail
- [Scripting](docs/lisp.md): panels, layouts, the bars, host functions,
  hooks, the buffer API and the Lisp itself
- [Plugins](docs/plugins.md): `use`, installing and updating plugins,
  the plugins screen, and finding plugins on GitHub
- [The command line](docs/cli.md): opening files from a shell, `-w` for
  `EDITOR`, stdin, the commands with no window, completions and the
  environment variables

Try the Lisp without the editor: `cargo run -p med-lisp --example repl`.

## Crates

| Crate | What |
| --- | --- |
| `med-core` | text buffer, undo, coordinate conversions |
| `med-vim` | modal editing engine |
| `med-lsp` | JSON-RPC transport for language servers |
| `med-git` | wrapper around the `git` CLI |
| `med-lisp` | scripting language |
| `med` | the GPUI application |

## Releasing

[release-plz](https://release-plz.dev) keeps a release PR open on `main` that
bumps the version and `CHANGELOG.md` from conventional commits. Merging it
tags `v{version}`, and `.github/workflows/release.yml` builds the packages
with [cargo-packager](https://github.com/crabnebula-dev/cargo-packager).
Each push to `main` runs the CI checks first, and the release waits for
them: a `main` that fails them is not tagged or packaged. To package
locally:

```sh
cargo install cargo-packager --locked
cargo build -p med --release
cargo packager -p med --release --formats app,dmg --out-dir "$PWD/dist"        # macOS
cargo packager -p med --release --formats deb,appimage --out-dir "$PWD/dist"   # Linux
```

A relative `--out-dir` is taken from `crates/med`. To rebuild a release's
packages, run the workflow by hand with its tag.

Each package carries `THIRD-PARTY-LICENSES.txt`, the licences of the crates
med is built from. cargo packager writes it first with
`scripts/third-party-licenses.sh`, so packaging needs
[cargo-about](https://github.com/EmbarkStudios/cargo-about) too (the flake has
it; else `cargo install cargo-about --locked --features cli`). A crate under
a licence not in `about.toml` stops the packaging until it is added there.

## Acknowledgements

- [GPUI](https://www.gpui.rs/) and [Zed](https://zed.dev/), which med is
  built on
- [Vim](https://www.vim.org/), whose modal editing `med-vim` follows
- [oil.nvim](https://github.com/stevearc/oil.nvim),
  [which-key.nvim](https://github.com/folke/which-key.nvim) and Emacs's
  dired, whose ideas the programs in [`examples/`](examples) take
- [tree-sitter](https://tree-sitter.github.io/) and its grammars
- [Catppuccin](https://github.com/catppuccin/palette), for the palette of
  the theme (MIT)

## License

MIT. See [LICENSE](LICENSE).
