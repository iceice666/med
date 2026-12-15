English | [繁體中文](cli.zh-TW.md)

# The command line

`med` in a shell opens files in a med window, as `code` and `zed` do,
and does a few things with no window. `med --help` lists the options.

## Opening files

```sh
med                      # the current directory
med path/to/project      # a project directory
med src/main.rs README.md
med src/main.rs:12       # at line 12, as compilers and grep print it
med src/main.rs:12:5     # at line 12, column 5
med +12 src/main.rs      # the same, as vim writes it
```

- The first directory given is the project. With none, a lone file's
  project is the git repository it is in, or else its directory; with
  no file either, it is the current directory (or home, when med is
  started from `/`, as Finder starts it).
- `file:12` is read as a line only when there is no file named
  `file:12`, and `file` (or its directory) is there. A file really named
  `main.rs:12` is opened as it is.
- After `--`, every argument is a path as it is: `med -- -n` opens a
  file named `-n`, and `med -- +3` one named `+3`.
- An option med does not know is an error (exit code 2).
- `-c CMD` runs an ex command once the files are open, as if typed after
  `:`. Give it more than once to run several, in order:
  `med -c vs -c 'eval (…)' a.rs`. `:eval` runs Lisp, so there is no
  `--eval`.
- Started with files (or `-`), med opens only those, and leaves the
  project's session as it was. With none, it opens what the project had
  open when it last quit there (see the README's Sessions).

## One med for every project

The first med listens on `med.sock` in the state directory. A `med`
started after it sends it the project, the files and the `-c` commands,
and exits: they open in the window of their project, or of the
innermost project they are in, or in a new window. med asks for that
window to come to the front, which macOS does not always do. Only you
can reach the socket, as `-c` can run code.

- `-n` (`--new-instance`) starts a med of its own. So do `--no-lsp`,
  `--no-session`, `--no-project-env` and `--config-dir`, which only a
  med starting can follow.
- A med from before an upgrade, still running, is another version: med
  says so. Quit it, or use `med -n`.

## Leaving the terminal

With no med running, `med` starts one in a session of its own and
exits: closing the terminal does not close med. What it prints goes to
`med.log` in the state directory (started again past 1 MiB).

- `--foreground` (or `MED_FOREGROUND=1`) keeps med in the terminal until
  it quits, printing what goes wrong there.
- A med started with no terminal, as Finder or a desktop launcher
  starts it, has no terminal to leave: it opens the window itself.

## Waiting: `-w`

`med -w` exits once the files it named are closed: each one's tab, in
every pane. With no file named, it waits until the window is closed.
This is what `git commit` and other programs that start an editor need:

```sh
export EDITOR="med -w"
git config --global core.editor "med -w"
```

- `-w` always goes through the socket, so it works with no terminal too,
  as from a git program with a window.
- A med that quits tells the ones waiting first, and they exit with 0.
  A med that stops before the files are closed (it crashed) makes them
  exit with 1.
- A file that got no tab (it could not be read) is not waited on.

## Reading stdin: `-`

```sh
git diff | med -
git log --oneline | med -w -   # exits once its tab is closed
```

`-` reads stdin to its end and opens the text in a tab of no file, named
`[No Name]`, after the files given, and shows it; `-c` runs in it.

- It is unsaved once edited, so `:q` does not lose it; `:w` says
  `No file name`, and `:w NAME` writes it to a file, which the tab is
  from then on.
- Line endings are kept: text read with `\r\n` is written with them. A
  last line with no newline gets one, as any file med writes.
- With `-w`, med waits until that tab is closed.
- Text that is not UTF-8 is refused, as a file that is not. Over 64 MiB
  is more than one med sends another: `med -n -` opens it in a med of
  its own.
- When stdin is a terminal, med says so and reads what you type until
  ctrl-d.
- After `--`, `-` is a file of that name: `med -- -`.

## Commands with no window

These are read only as the first argument; to open a file of that name,
write `med ./doctor` or `med -- doctor`. They print to the terminal and
exit with 0 when it went well, 1 when not, and 2 for a mistake in the
command line.

| Command | What it does |
| --- | --- |
| `med doctor` | Says where med looks for things and what it finds: its directories, the init file, the plugins, git and curl, and the language servers of this directory's project. |
| `med plugin install [NAME]` | Lists the commits the plugins the init file uses (or the one named) would be installed at, asks, and installs those. With stdin not a terminal, it only lists, and exits with 1. `--yes` installs without listing or asking. |
| `med plugin update [NAME]` | The same, for what changed in the installed plugins. |
| `med plugin list` | The plugins the init file uses, and the commit each is at. |
| `med plugin check` | What is wrong with the plugins, as `:plugin.check` says. |
| `med config install [REF] [--force]` | Writes the example configuration, as `:install_default_config` does; at this version's tag, or `REF`. `--force` overwrites. |
| `med install-cli [DIR] [--force]` | Puts `med` on the shell's PATH, as `:install_cli` does (below). |
| `med completions SHELL` | Prints the shell completions for `bash`, `zsh`, `fish`, `elvish` or `powershell` (below). |

## Putting med on the PATH

`:install_cli` in med (or `med install-cli`) links the med running into
`~/.local/bin`: med.app, an AppImage or a build of your own alike. Give
it another directory to link there instead (`:install_cli
/usr/local/bin`; `~` is your home). `!` (or `--force`) replaces a `med`
that is there. Where med may not write, it shows the `sudo ln -sf …` to
run, and if the directory is not on your PATH, it says so.

The `.deb` puts `med` in `/usr/bin` itself, and the Homebrew cask
(`brew install --cask iceice666/tap/med`) in Homebrew's `bin`.

## Shell completions

`med completions SHELL` prints what makes the shell complete med's
options, commands and paths. Put it where your shell reads completions:

```sh
med completions bash > ~/.local/share/bash-completion/completions/med
med completions fish > ~/.config/fish/completions/med.fish
# zsh: a directory in $fpath, before compinit runs in ~/.zshrc
mkdir -p ~/.zfunc && med completions zsh > ~/.zfunc/_med
#   and in ~/.zshrc: fpath=(~/.zfunc $fpath); autoload -U compinit; compinit
```

The `.deb` and the Homebrew cask install them for bash, zsh and fish.
med.app carries them in `Contents/Resources/completions`, which the cask
links. The release workflow writes the cask with
`scripts/homebrew-cask.sh` into
[iceice666/homebrew-tap](https://github.com/iceice666/homebrew-tap).

## Options

| Option | What it does |
| --- | --- |
| `-c CMD` | Run an ex command once the files are open; may be given more than once |
| `-n`, `--new-instance` | Start a med of its own |
| `-w`, `--wait` | Exit once the files (or the window) are closed |
| `--foreground` | Stay in the terminal until med quits (as `MED_FOREGROUND`) |
| `--no-lsp` | Start no language servers (as `MED_NO_LSP`) |
| `--no-session` | Neither open nor keep the project's session (as `MED_NO_SESSION`) |
| `--no-project-env` | Keep med's own environment, not the login shell's and direnv's (as `MED_NO_PROJECT_ENV`) |
| `--config-dir DIR` | Where the init file and themes are (as `MED_CONFIG_DIR`) |
| `--state-dir DIR` | Where sessions, undo history, unsaved changes, crash logs, plugins, the socket and the log are (as `MED_STATE_DIR`) |
| `-h`, `--help` | Print the options |
| `-V`, `--version` | Print the version |

An option wins over its variable. `--serve`, which completions list too,
is for med's own use: it is how a med leaving the terminal starts the one
that stays.

## Environment variables

| Variable | What it does |
| --- | --- |
| `MED_CONFIG_DIR` | Where the init file is; default `$XDG_CONFIG_HOME/med`, else `~/.config/med` |
| `MED_STATE_DIR` | Where med keeps what it writes; default `$XDG_STATE_HOME/med`, else `~/.local/state/med` |
| `MED_FONT`, `MED_FONT_SIZE` | The font, and its size (default 14) |
| `MED_NO_LSP`, `MED_NO_SESSION`, `MED_NO_PROJECT_ENV` | As the options above, when set, even to nothing |
| `MED_NO_RECOVERY` | Keep no unsaved changes on disk, when set, even to nothing (see [Keys](keys.md#keys)) |
| `MED_FOREGROUND` | As `--foreground`, when set to anything but nothing |
| `MED_EXAMPLES_DIR` | Take `med:` plugins from this checkout of `examples/`, as they are |
