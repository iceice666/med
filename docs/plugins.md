# Plugins

A plugin is a directory of programs, declared in the init file with
`use`; from a directory on this computer, from GitHub, or one of med's
own [examples](examples.md). The language they are written in, and
modules, are in [Scripting](lisp.md#scripting-language).

## Using a plugin

`use` runs a plugin's entry file, `init.mlisp` unless `:entry` names
another, then and there, as `load` would:

```lisp
(use "~/code/med-harpoon")                        ; a directory here
(use "plugins/zen" :path "zen" :entry "zen.mlisp") ; in it, at zen/zen.mlisp
(use "plugins/rss" :disabled true)                ; there, but not loaded
(use "~/code/med-zen"
     :config (fn () (set! zen/width 100)))        ; called once it is loaded
```

- The plugin's name is that of the module its entry file declares; if
  it declares none, it is the directory's, without `med-` in front, and
  its programs are in `user`. The `module` form is read before anything
  in the file is run.
- A relative path is looked for as `load` looks for one.
- What goes wrong in a plugin stops that plugin, not the init file: it
  is said, and `use` gives `nil`. So does a directory that is not
  there.
- Once a plugin is loaded, using it again only calls its `:config`.
  Another plugin of the same name is a mistake, and is not loaded.
- `(plugins)` lists them: see [For programs](#for-programs).
- `:plugin.reload` runs the init file again, as
  `:workspace.reload_init` does.

## Plugins from GitHub

A plugin from GitHub is named `gh:owner/repo`, with `:ref` for a tag,
branch or commit (the default branch if none) and `:path` for a
directory in the repository:

```lisp
(use "gh:someone/med-harpoon" :ref "v1.2")
(use "gh:someone/plugins" :path "zen" :entry "zen.mlisp")
```

- `use` never goes to the network. It loads the plugin from the commit
  `plugins.lock` says, if that commit is checked out on this computer;
  if not, it says that the plugin is not installed, and goes on.
- `:plugin.install` fetches the plugins the init file used that are not
  installed, or not at the ref `use` gives (`:plugin.install harpoon`
  only that one), and lists them in a tab with the commit each would be
  at. Nothing is installed yet: a plugin can do anything the init file
  can, so read what it is first. `:plugin.install!` then installs the
  commits listed, writes them in `plugins.lock` and runs the init file
  again. Given with `!` straight away, it installs without listing. A
  plugin `plugins.lock` has, but that is not checked out here, is
  installed at that commit with no list.
- `plugins.lock` is beside the init file, so that it goes with it to
  another computer. It names commits, never branches: a branch that
  moves changes nothing until it is installed again.
- If `use` asks for another ref than the one installed, the installed
  commit is loaded, and that is said: `:plugin.sync` changes it.
- `:plugin.sync` makes this computer what `plugins.lock` and `use`
  say, with nothing listed first: it checks out the commits that are
  not here (on a new computer, say), and changes to the ref `use` asks
  for where that changed. Plugins the lockfile does not have are left
  for `:plugin.install`.
- `:plugin.update` (or `:plugin.update harpoon`) fetches, and lists
  the commits each plugin is behind its ref by, and what they changed.
  `:plugin.update!` then changes to the commits listed (only for the
  plugins still at the commit they were listed from), and runs the
  init file again. With no list since the last `:plugin.update!`, it
  changes to the latest straight away.
- `:plugin.rollback harpoon` puts a plugin back at the commit it was at
  before; with no name, those the last `:plugin.update!` changed. The
  last five commits of each are remembered.
- `:plugin.disable harpoon` stops loading a plugin on this computer,
  and `:plugin.enable harpoon` loads it again; the init file stays as
  it is. This works for plugins in directories here too.
- `:plugin.remove harpoon` takes a plugin out of `plugins.lock` and
  deletes its files. Its `use` is left in the init file, to take out
  by hand.
- `:plugin.clean` takes out of `plugins.lock` the plugins the init file
  did not use when it last ran, and deletes the files of commits no
  plugin is at (those `:plugin.rollback` would go back to too). If the
  init file stopped part way, or a plugin was not loaded, the lockfile
  is kept as it is: they may use more than was seen.
- `:plugin.check` lists in a tab, all at once, what startup says only
  the last of: whether the init file stopped part way, the plugins not
  loaded and why (an error, a newer med, what they need), those whose
  `:config` failed, those not installed, and where `use` and
  `plugins.lock` do not agree. It also lists, without counting them as
  problems: the plugins turned off, and where;
  what one plugin binds, defines or sets over another's; the commands
  and panels a plugin makes that are not named after its module, as
  `harpoon.mark` and `harpoon` are for `harpoon`; how long each took to
  load; and all that was said as the init file ran.
- `:plugin.eject harpoon` copies a plugin as it is installed to
  `plugins/harpoon/` in the configuration directory, to change it
  there; its `use` is then to be changed to that directory.
- A plugin's `module` form can say what else it needs, and which med:

  ```lisp
  (module harpoon
    :requires ("gh:someone/med-picker")   ; each as use names it
    :med ">=0.3.0")                       ; only >= is understood
  ```

  `use` loads what it `:requires` first, as `use` would (at the ref in
  `plugins.lock`), unless it is loaded already, or a plugin by the same
  name is, as a copy in a directory is; if one cannot be loaded,
  neither is the plugin. So plugins that need each other in a circle
  are none of them loaded. A plugin that needs a newer med is not run
  at all. A directory in `:requires` is found from the init file, not
  from the plugin. When `:plugin.install` (and `:plugin.update`) lists
  what it would do, it fetches what a plugin requires too, lists it
  with what needs it, and keeps it in `plugins.lock` marked
  `"implicit"`; only what was listed is installed. `:plugin.sync` says
  what a plugin needs that is not installed, and brings back the
  `"implicit"` ones on a computer that has none. Using it from the
  init file as well calls only that `use`'s `:config`, once it is
  loaded, and its `:ref` is the one kept from then on. Names from it
  are had with `(import picker)`.
- `med:name` is one of med's own [examples](examples.md):
  `examples/name.mlisp` of med's repository, at the tag of the med that
  runs it (`v0.3.0`), unless `:ref` gives another. They share one clone
  and one checkout. After med is upgraded, the examples of the version
  before are loaded, and that is said, until `:plugin.sync`. With
  `MED_EXAMPLES_DIR`, or `(set-option 'med-examples-dir
  "~/code/med/examples")` before them, they are taken from that
  directory as they are, never installed: for working on the examples.
- What is this computer's alone (the plugins turned off, the commits
  to go back to, what searches found lately) is in
  `$MED_STATE_DIR/plugins/state.json`.
- Repositories are cloned with `git` (so private ones work as they do
  for git) into `$MED_STATE_DIR/plugins/github.com/<owner>/<repo>/git`,
  and each commit is checked out beside it, in `worktrees/<sha>`.

## Loading a plugin when it is needed

With many plugins, one can be put off until it is needed: `use` then
checks it is there, but runs nothing in it, and something stands in for
it until then.

```lisp
(use "gh:someone/med-rss" :on-command "rss.open")    ; when :rss.open is run
(use "gh:someone/med-zig" :on-language "zig")        ; when a zig file is entered
(use "gh:someone/med-big" :on-key '(normal "<Space>B")) ; when the keys are typed
```

- `:on-command` stands in for the command (or each in a list): run, it
  loads the plugin, then runs the plugin's own, with what was given it.
- `:on-key` binds the keys (a table and keys as `bind` takes them,
  quoted, or a list of such) to a command that loads the plugin,
  `big.load` (`big.load_1`, `big.load_2` for several); in an editor's
  mode the keys are then typed again, for what the plugin bound them
  to.
- `:on-language` loads it once a file of the language (as the status
  bar names it) is entered, or at once if one is up; what the plugin
  adds to `buffer-entered` is told of that file.
- A plugin put off is loaded too when another `:requires` it, or
  `import`s its module.
- What stands in for it is its own: `:help` and `plugin-owner` say so.
  `:plugin.check` lists the plugins put off, and what for. `use` gives
  `nil` for one put off, and its `:config` is called once it is loaded.
- What the init file does after the `use` is done before the plugin
  is loaded, and the plugin then does what it does over it: to bind
  its keys another way, or set its options, do it in `:config`.
- Once it is loaded, a reload loads it again at once, so what it made
  goes on working; one not needed yet is put off again.
- Used again, it stands in for what that `use` puts it off until too,
  and its `:config` is called after the first's; a `use` that does not
  put it off loads it then.
- The `big.load` commands, and what waits for a file of its language,
  are taken away once it is loaded, unless it bound nothing else to
  the keys. A count typed before the keys, or the command, is passed
  on.

## The plugins screen

`med:plugins` (one of med's examples, in the init file
`:install_default_config` writes) shows the plugins on a screen of
their own: `space P`, or `:plugins.open`. `tab` goes from one of its
tabs to the other, and `escape` puts it away (`q` too, except in the
search, where it is typed).

- **Installed**: each plugin the init file used, with its version, how
  it is (loaded, off, failed, not installed) and how long it took to
  load. `j` and `k` move, `enter` shows all of the one selected: what
  its `module` form says, what it exports, what it defined and bound
  (and whether another did so over it since), and what changed in it.
  `c` asks GitHub what changed in each plugin. `u` lists what changed in
  the one selected, with the diff, in a tab (`:plugin.update`), for
  `:plugin.update!` to change to it (only for one from a repository).
  `d` turns it off or on again (`:plugin.disable`, `:plugin.enable`),
  `x` takes it away after asking (`:plugin.remove`), `e` copies it
  beside the init file (`:plugin.eject`), `R` reads it all again.
- **Search**: what is typed is looked for on GitHub, among the
  repositories with the topic `med-plugin`, the most starred first.
  The arrows (or `ctrl-n` and `ctrl-p`) move, and `enter` opens the init
  file with `(use "gh:owner/repo")` put at its end, not saved: read it,
  `:w`, then `:plugin.install`.

## Finding plugins

A plugin is found when its repository on GitHub has the topic
`med-plugin`: give yours that topic for others to find it. A search is
made only from the search tab, never as med starts. GitHub answers ten
searches a minute to those not signed in, so a search waits for typing
to stop, and what it found is kept in `state.json` for five minutes.
With `GITHUB_TOKEN` set, it is sent with each search, which lets more be
asked.

## For programs

A screen of one's own can be made with what `med:plugins` uses:

- `(plugins)`: what `use` was given since the init file last ran, each
  as `(:name :source :ref :sha :installed :enabled :loaded :put-off
  :error :load-ms)`, `:put-off` true for one not loaded until it is
  needed.
- `(plugin-info name)`: all of that for one plugin, with what its
  `module` form says (`:description :requires :med`), its `:entry`
  file, the names it `:exports`, and what it `:did`: each a command,
  key, panel, hook, option or `open-with` extension, as `(:kind command
  :name "harpoon.mark" :counts true)` (a key has `:table` and `:keys`, an
  extension `(:kind opener :extension "png")`), `:counts` being false
  where another did the same since. `nil` if no plugin is called that.
- `(plugin-owner kind name)`: who last defined a command, a panel or an
  option, bound a key, or gave `open-with` an extension: `(:plugin
  :module :file)`, `:plugin` being `nil` for one that is no plugin's, as
  the init file's own. Kind is `'command`, `'panel`, `'option`, `'key` or
  `'opener`; a key is named as `bind` names it, `'(normal "<Space>g")`.
  `nil` if no program did.
- `(plugin-updates function)`: fetches the plugins installed from
  repositories, off the main thread, and calls the function with a list
  of `(:name :source :from :to :log)` (`:log` `nil` for one that has not
  changed; `(:name :source :error)` for one that could not be fetched)
  and `nil`, or with `nil` and what went wrong. It only tells:
  `:plugin.update!` changes only to what `:plugin.update` listed.
- `(plugin-search query function)`: the repositories the words find, as
  above, the function called with a list of `(:repo :description
  :stars :updated :url)` and `nil`, or `nil` and what went wrong. As
  with `grep`, only the last search asked for is answered.
- `(plugin-add source)`: opens the init file and puts `(use source)` at
  its end, not saved; `source` is `"gh:owner/repo"` or `"owner/repo"`.
  `false` if the init file uses it already.
- `(plugin-load name)` loads the plugin called `name` that `use` put
  off, now, and gives whether this loaded it: `false` if it was not put
  off (one loaded before, say), or did not load. Given a file's path too, what the plugin adds
  to `buffer-entered` is told of that file, as if it were entered.
- `(modules)` gives the names of the modules there are, and
  `(module-exports name)` what one exports (`nil` if there is no such
  module).
