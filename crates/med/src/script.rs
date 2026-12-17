//! The editor's end of its scripting language, `med-lisp`.
//!
//! There is one interpreter for the application. It runs the user's
//! `init.mlisp` at startup and whatever is given to `:eval`, and programs
//! change the editor through the functions defined here:
//!
//! ```lisp
//! (bind 'normal "<Space>n" "workspace.next_tab")
//! (bind '(normal visual) "gh" "editor.hover")
//! (bind 'tree "x" "tree.close")        ; a panel's keys
//! (bind-keys 'normal "Y" "y$")         ; keys typed in place of others
//! (defkeys 'listing)                   ; a table for buffers to be in
//! (bind 'listing "<CR>" "user.open")   ; in normal mode there; also
//!                                      ; listing.visual, .operator, .insert
//! (set-buffer-keys '(listing))         ; the tab up is in it
//! (set-buffer-option 'tab-width 8)     ; the tab up's own; also
//!                                      ; relative-number, format-on-save,
//!                                      ; format-on-type, auto-pairs, scroll-off,
//!                                      ; cursor-line, color-column, wrap,
//!                                      ; text-width,
//!                                      ; inlay-hints, code-lens, semantic-tokens,
//!                                      ; document-colors, linked-editing,
//!                                      ; indent-guides, whitespace,
//!                                      ; sticky-scroll, injections,
//!                                      ; git-gutter, ligatures
//! (reset-buffer-option 'tab-width)     ; back to set-option's
//! (buffer-language)                    ; "rust", "markdown", "text"
//! (on-filetype '("v" "sv") f)          ; f called with the path of each
//!                                      ; file of the type entered
//! (unbind 'normal "gt")
//! (set-option 'font-size 16)           ; also ui-font-size, font-family,
//!                                      ; line-height,
//!                                      ; font-weight, font-features,
//!                                      ; ligatures, font-fallbacks,
//!                                      ; terminal-font-family,
//!                                      ; terminal-font-size,
//!                                      ; terminal-line-height, terminal-split,
//!                                      ; lsp, key-timeout,
//!                                      ; auto-pairs, format-on-save,
//!                                      ; tab-width, relative-number,
//!                                      ; scroll-off, cursor-line,
//!                                      ; color-column, wrap, text-width,
//!                                      ; undo-file,
//!                                      ; inlay-hints, code-lens, semantic-tokens,
//!                                      ; document-colors, linked-editing,
//!                                      ; format-on-type,
//!                                      ; indent-guides, whitespace,
//!                                      ; sticky-scroll, injections,
//!                                      ; git-gutter, theme,
//!                                      ; project-env,
//!                                      ; med-examples-dir
//! (message "ready")                    ; shown in the status bar
//! (theme-color 'red)                   ; "#f38ba8", of the theme in use
//! (set-theme-color 'accent "#cba6f7")  ; over every theme; nil for its own
//!
//! (defcommand "user.save-and-close" "Write the file, then close its tab"
//!   (fn ()
//!     (run "workspace.save")
//!     (run "workspace.close_tab")))
//! (run "workspace.edit" "notes.md")    ; a command, with its argument
//! (current-file)  (project-root)
//! (recent-projects) (open-project dir) ; projects, a window to each
//! (open-file "src/main.rs" 12 1)       ; in a tab, at a line and column
//! (open-scratch "notes" "text" save)   ; a tab of text that is no file
//! (scratch-name)                       ; which, if it is the one up
//! (panes) (with-pane 1 thunk)         ; the panes, and working in another
//! (modified?)                          ; has the tab up unsaved changes
//! (focus-editor)
//! (load "tree.mlisp")                  ; another file, from beside this one
//! (load "gh:me/conf/tree.mlisp@v1")    ; or from GitHub: github.rs
//! (add-hook 'files-changed refresh)    ; be told of something: HOOKS
//! (bindings 'normal "<Space>")         ; the keys that can follow others
//! (def timer (after 300 show))         ; call a function in 300 ms
//! (cancel timer)                       ; or not after all
//! (cursor) (insert "x") (decorate ...) ; the file being edited: buffer_api.rs
//! (defpanel 'notes :at 'right ...)     ; a panel: user_panel.rs, panel.rs
//! (list-dir path) (git 'status ...)    ; the project's files: host.rs
//! ```
//!
//! A mode, a panel or an option is named by a symbol, a keyword or a
//! string.
//!
//! A program that a workspace starts (`:eval`, a command of the user's) is
//! not run there and then but once the workspace is done with the key that
//! asked for it. By then no view is in the middle of an update, so the
//! program can run commands and read from views as it goes: `run` has
//! taken effect when it returns.
//!
//! What takes time (walking the project, a search, git) is done off the
//! main thread: the function that asks for it gives a function to call
//! with the result, and returns at once.

use crate::commands::{Args, Commands, Handler, RunCommand};
use crate::github::GitHubFile;
use crate::host::record;
use crate::keymap::PanelKeymaps;
use crate::user_panel::UserPanels;
use crate::workspace::Workspace;
use crate::{Settings, VimGlobal};
use gpui::{
    Action, AnyWindowHandle, App, AppContext as _, Context, FontWeight, Global, KeyBinding,
    KeyBindingContextPredicate, NoAction, SharedString, Task, WeakEntity, Window,
};
use med_lisp::{Arity, Call, Error, ErrorKind, Interp, Value};
use med_vim::{Awaiting, Bound, MapMode, NextKey, PendingKeys, format_keys, parse_keys};
use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

/// A program that never ends must not take the window with it: it is
/// stopped after this many steps, a fraction of a second.
const STEP_LIMIT: u64 = 10_000_000;

/// A layout is run every time its panel is drawn, and gets far less.
const DRAW_STEP_LIMIT: u64 = 200_000;

/// What a program can ask to be told of, with `add-hook`:
/// - `opened`: a window is up, and there is a project to look at.
/// - `files-changed`: files may have changed on disk: one was saved, the
///   window came to the front, or `workspace.sync` was run.
/// - `locations`: there is a list of places to choose from (the
///   references to a name); the function is called with the list, each
///   place a `(:path :file :line :col :text)`, with an `:index` when
///   they are kept as a list to go through: which of it the place is,
///   for `(location-go index)`.
/// - `locations-changed`: the list of places being gone through is
///   another, or another of its places was gone to. No arguments:
///   `(locations)` has what there is.
/// - `keys-pending`: the keys typed so far started a command, went on
///   with one, or are done with it. The function is called with what the
///   command waits for, `(:tables :keys :typed :awaiting)` as
///   [`pending_value`] makes it, or with nil once nothing is half typed.
/// - `buffer-entered`: another file is the one being edited; the
///   function is called with its path, or nil if it has no name yet.
/// - `buffer-changed`: the text of the file being edited changed.
/// - `buffer-written`: the file being edited was written; the function
///   is called with its path.
/// - `cursor-moved`: the cursor is somewhere else.
/// - `mode-changed`: the editor went into another mode; the function is
///   called with it, as `(mode)` gives it.
/// - `diagnostics-changed`: a language server has something new to say
///   about a file; the function is called with the file's path.
/// - `theme-changed`: a theme was put on that brought other colors; the
///   function is called with its name.
/// - `panel-tab-closed`: a panel's tab was closed; the function is called
///   with its number, its panel's name and the value it was opened with.
/// - `window-blurred`, `window-focused`: the window stopped being the one
///   keys go to, or became it again.
/// - `git-mark-clicked`: the mark of git beside a line was clicked; the
///   function is called with the line, from 1, the cursor on it.
const HOOKS: &[&str] = &[
    "opened",
    "files-changed",
    "locations",
    LOCATIONS_CHANGED,
    KEYS_PENDING,
    "buffer-entered",
    "buffer-changed",
    "buffer-written",
    "cursor-moved",
    "mode-changed",
    "diagnostics-changed",
    "terminal-exited",
    THEME_CHANGED,
    PANEL_TAB_CLOSED,
    WINDOW_BLURRED,
    WINDOW_FOCUSED,
    GIT_MARK_CLICKED,
];

pub(crate) const GIT_MARK_CLICKED: &str = "git-mark-clicked";

pub(crate) const LOCATIONS_CHANGED: &str = "locations-changed";

pub(crate) const WINDOW_BLURRED: &str = "window-blurred";

pub(crate) const WINDOW_FOCUSED: &str = "window-focused";

pub(crate) const PANEL_TAB_CLOSED: &str = "panel-tab-closed";

pub(crate) const THEME_CHANGED: &str = "theme-changed";

const KEYS_PENDING: &str = "keys-pending";

/// The key table of the shortcuts the window system handles (`cmd-s`).
pub(crate) const APP_TABLE: &str = "app";

pub(crate) const MODES: &[(&str, MapMode)] = &[
    ("normal", MapMode::Normal),
    ("visual", MapMode::Visual),
    ("operator", MapMode::Operator),
    ("insert", MapMode::Insert),
];

pub struct Script {
    /// `None` while a program runs: the program has the interpreter, and
    /// the application as its host.
    interp: Option<Interp>,
    /// What programs said with `message`, and what went wrong with the
    /// init file, until someone shows it.
    messages: Vec<String>,
    /// What was said while the init file last ran, all of it: only the
    /// last is shown then, and `plugin.check` lists the rest.
    pub(crate) init_messages: Vec<String>,
    /// An init file was run since everything was last reset: one may
    /// have stopped part way only then.
    init_ran: bool,
    /// The workspace the running program was started from, if any.
    origin: Option<Origin>,
    /// The running program is describing a panel that is being drawn: it
    /// may compute, but not change the editor.
    drawing: bool,
    /// The functions to call when something happens, by what happens.
    hooks: HashMap<&'static str, Vec<Value>>,
    /// The functions that open files of each extension (lowercase, no
    /// dot) in place of an editor: `open-with`'s.
    openers: HashMap<String, Value>,
    /// The functions `on-filetype` gave, each with the file types it is
    /// for: extensions (lowercase, no dot) and language names.
    filetypes: Vec<(Vec<String>, Value)>,
    /// What `after` is waiting to call, by the number it gave `cancel`.
    timers: HashMap<i64, Task<()>>,
    /// The number the last timer got.
    last_timer: i64,
    /// The files being loaded, the innermost last: `load` looks beside it.
    loading: Vec<Loading>,
    /// The init file that was run, to run again.
    init_file: Option<PathBuf>,
    /// The shortcuts programs have bound in the `app` table, and the
    /// command each runs.
    app_keys: HashMap<String, String>,
    /// Where in the window system's keymap each binding a program made in
    /// the `app` table is, `unbind`'s too: the keymap only ever grows, so
    /// these stay where they are until [`reset_all`] takes them out.
    app_bindings: Vec<usize>,
    /// The options as they were before a program first changed one since
    /// the init file was last run, and whether brackets closed then.
    options_before: Option<(Settings, bool)>,
    /// How many times the init file has been run over everything: a
    /// function left to be called later by a program from before is not.
    generation: u64,
    /// Who defined or bound each thing, the first first.
    owners: HashMap<Thing, Vec<Source>>,
    /// The plugins `use` was given, in the order it was.
    pub(crate) plugins: Vec<crate::plugins::Plugin>,
    /// The init file last ran to its end.
    init_finished: bool,
    /// Set to stop the search that is under way: a new one takes over.
    pub(crate) search: Arc<AtomicBool>,
    /// The language of the tab up in each workspace, as it was when it
    /// was entered: kept to be known while a workspace is being changed,
    /// when it cannot be read.
    languages_up: HashMap<gpui::EntityId, String>,
    /// The plugins that were loaded when everything was last reset: a
    /// plugin needed then is loaded at once, not put off again.
    loaded_before: HashSet<String>,
    /// While the init file runs: how many things were said before it.
    init_said_from: Option<usize>,
    /// What drawing each panel cost the last time, by the panel's name,
    /// for `:lisp-stats`.
    pub(crate) draw_costs: HashMap<String, PanelCost>,
}

impl Global for Script {}

/// What calling a layout's functions cost: the steps they took, how long
/// they ran and how many calls it was.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct DrawCost {
    pub(crate) calls: u32,
    pub(crate) steps: u64,
    pub(crate) time: Duration,
}

impl DrawCost {
    pub(crate) fn add(&mut self, other: DrawCost) {
        self.calls += other.calls;
        self.steps += other.steps;
        self.time += other.time;
    }
}

/// What drawing one panel cost the last time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct PanelCost {
    /// Its layout's function.
    pub(crate) layout: DrawCost,
    /// The functions of the rows of its lists drawn since, together:
    /// they are drawn apart from the layout, and only those that are
    /// seen.
    pub(crate) rows: DrawCost,
}

/// Which of a panel's functions a [`DrawCost`] is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DrawPart {
    Layout,
    Rows,
}

/// Keep what drawing a part of the panel `panel` cost just now.
pub(crate) fn record_draw(panel: &str, part: DrawPart, cost: DrawCost, cx: &mut App) {
    let costs = &mut cx.global_mut::<Script>().draw_costs;
    // Drawn every frame: no new key for a panel that has one.
    if !costs.contains_key(panel) {
        costs.insert(panel.to_string(), PanelCost::default());
    }
    let Some(kept) = costs.get_mut(panel) else {
        return;
    };
    match part {
        // A new drawing: its rows come after.
        DrawPart::Layout => {
            *kept = PanelCost {
                layout: cost,
                rows: DrawCost::default(),
            }
        }
        DrawPart::Rows => kept.rows.add(cost),
    }
}

/// What `run` runs commands in, and the views a program reads from.
#[derive(Clone)]
pub(crate) struct Origin {
    window: AnyWindowHandle,
    workspace: WeakEntity<Workspace>,
}

/// Who did something to the editor: the file being loaded, if one is,
/// and the module of the code that did it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Source {
    pub(crate) file: Option<String>,
    pub(crate) module: String,
}

impl Source {
    /// Where it came from, as `:help` says it: the file, with home as
    /// `~`, or the module; `None` for what was typed (`:eval`) or run in
    /// `user` with no file being loaded.
    pub(crate) fn describe(&self) -> Option<String> {
        match (&self.file, self.module.as_str()) {
            (Some(file), "user") => Some(crate::workspace::tilde(file)),
            (Some(file), module) => Some(format!(
                "{} (module {module})",
                crate::workspace::tilde(file)
            )),
            (None, "user") => None,
            (None, module) => Some(format!("module {module}")),
        }
    }
}

/// What a program can define or bind, by its name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Thing {
    Command(String),
    /// A table, as `bind` names it, and keys in its notation.
    Key(String, String),
    Panel(String),
    Hook(String),
    Option(String),
    /// An extension a function opens files of, as `open-with` gave it.
    Opener(String),
}

/// Remember that the running program did `thing`.
pub(crate) fn note_owner(call: &mut Call<'_>, thing: Thing) -> Result<(), Error> {
    let module = call.interp.current_module().name().to_string();
    let script = app(call)?.global_mut::<Script>();
    let file = script
        .loading
        .last()
        .map(|loading| loading.from.to_string());
    let source = Source { file, module };
    let owners = script.owners.entry(thing).or_default();
    if owners.last() != Some(&source) {
        owners.push(source);
    }
    Ok(())
}

/// Every thing a program did, with who did it, the first first.
pub(crate) fn all_owners(cx: &App) -> impl Iterator<Item = (&Thing, &[Source])> {
    let owners = &cx.global::<Script>().owners;
    owners
        .iter()
        .map(|(thing, sources)| (thing, sources.as_slice()))
}

/// Who did `thing`, the first first, the one that counts last.
pub(crate) fn owners<'a>(thing: &Thing, cx: &'a App) -> &'a [Source] {
    cx.global::<Script>()
        .owners
        .get(thing)
        .map_or(&[], Vec::as_slice)
}

/// Who left a function to be called later: the workspace the program was
/// started from, if any, and the interpreter it ran in.
pub(crate) struct Caller {
    pub(crate) origin: Option<Origin>,
    generation: u64,
}

/// A file being loaded.
struct Loading {
    from: Place,
    /// What it loads from GitHub is downloaded again: it was loaded with
    /// `:fetch`, or by a file that was.
    fetch: bool,
}

/// Where a file is.
enum Place {
    File(PathBuf),
    GitHub(GitHubFile),
}

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Place::File(path) => write!(f, "{}", path.display()),
            Place::GitHub(file) => write!(f, "{file}"),
        }
    }
}

/// How the command being run was invoked, as a program sees it: the rest
/// of the command line, the count typed before the key (or nil), whether
/// there was a `!`, and the first and the last line of the range before
/// the name, from 1 (or nil).
const INVOCATION: [&str; 4] = [
    "command-arg",
    "command-count",
    "command-bang",
    "command-range",
];

fn invocation(args: &Args) -> [Value; 4] {
    [
        Value::from(args.arg.as_str()),
        args.count
            .map_or(Value::Nil, |count| Value::Int(count as i64)),
        Value::Bool(args.bang),
        args.range.map_or(Value::Nil, |(first, last)| {
            Value::list([Value::Int(first as i64 + 1), Value::Int(last as i64 + 1)])
        }),
    ]
}

/// An interpreter with nothing defined in it but what the editor gives
/// every program.
fn new_interp() -> Interp {
    let mut interp = Interp::new();
    interp.set_step_limit(Some(STEP_LIMIT));
    define_functions(&mut interp);
    crate::panel::define_functions(&mut interp);
    crate::user_panel::define_functions(&mut interp);
    crate::host::define_functions(&mut interp);
    crate::buffer_api::define_functions(&mut interp);
    crate::text_view::define_functions(&mut interp);
    crate::lsp_config::define_functions(&mut interp);
    crate::plugins::define_functions(&mut interp);
    interp.set_module_loader(Some(crate::plugins::load_for_import));
    for (name, value) in INVOCATION.iter().zip(invocation(&Args::default())) {
        interp.define(name, value);
    }
    interp
}

pub fn init(cx: &mut App) {
    cx.set_global(Script {
        interp: Some(new_interp()),
        messages: Vec::new(),
        init_messages: Vec::new(),
        init_ran: false,
        origin: None,
        drawing: false,
        hooks: HashMap::new(),
        openers: HashMap::new(),
        filetypes: Vec::new(),
        timers: HashMap::new(),
        last_timer: 0,
        loading: Vec::new(),
        init_file: None,
        app_keys: HashMap::new(),
        app_bindings: Vec::new(),
        options_before: None,
        generation: 0,
        owners: HashMap::new(),
        plugins: Vec::new(),
        init_finished: false,
        search: Arc::default(),
        languages_up: HashMap::new(),
        loaded_before: HashSet::new(),
        init_said_from: None,
        draw_costs: HashMap::new(),
    });
}

/// Forget everything programs did to the editor, as before the init file
/// is run again: their names and commands, the keys they bound, the
/// options they set, their panels, hooks, colors and language servers,
/// and what they were waiting to do. What a program gave a tab of its own
/// stays with the tab (its keys, what `:w` does there, its options and
/// marks), so a listing that is open goes on working.
///
/// The interpreter must not be running: the program has it, and would
/// put it back over the new one.
fn reset_all(cx: &mut App) {
    let script = cx.global_mut::<Script>();
    debug_assert!(script.interp.is_some(), "reset while a program runs");
    script.interp = Some(new_interp());
    script.generation += 1;
    script.hooks.clear();
    script.openers.clear();
    script.filetypes.clear();
    script.timers.clear();
    script.app_keys.clear();
    script.owners.clear();
    script.loaded_before = (script.plugins.iter())
        .filter(|plugin| plugin.loaded)
        .map(|plugin| plugin.name.clone())
        .collect();
    script.plugins.clear();
    script.init_finished = false;
    script.init_ran = false;
    script.init_messages.clear();
    let app_bindings = std::mem::take(&mut script.app_bindings);
    let options_before = script.options_before.take();

    cx.global_mut::<Commands>().remove_scripts();
    cx.global_mut::<VimGlobal>().0.keymap = med_vim::Keymap::empty();
    cx.global_mut::<VimGlobal>().0.forget_operators();
    cx.set_global(PanelKeymaps::default());
    if !app_bindings.is_empty() {
        let keymap = cx.key_bindings();
        let kept: Vec<KeyBinding> = keymap
            .borrow()
            .bindings()
            .enumerate()
            .filter(|(at, _)| !app_bindings.contains(at))
            .map(|(_, binding)| binding.clone())
            .collect();
        cx.clear_key_bindings();
        cx.bind_keys(kept);
    }
    if let Some((settings, auto_pairs)) = options_before {
        cx.set_global(settings);
        cx.global_mut::<VimGlobal>().0.auto_pairs = auto_pairs;
        crate::theme::apply(None, cx);
    }

    crate::user_panel::reset(cx);
    crate::theme::clear_colors(cx);
    crate::lsp_config::reset(cx);
    cx.refresh_windows();
}

/// Remember the options as they are, before a program changes one: what
/// [`reset_all`] puts back.
fn keep_options(cx: &mut App) {
    if cx.global::<Script>().options_before.is_none() {
        let before = (
            cx.global::<Settings>().clone(),
            cx.global::<VimGlobal>().0.auto_pairs,
        );
        cx.global_mut::<Script>().options_before = Some(before);
    }
}

/// Bind `binding` in the window system's keymap for a program, keeping
/// where it went for [`reset_all`] to take it out.
fn bind_app_key(binding: KeyBinding, cx: &mut App) {
    let at = cx.key_bindings().borrow().bindings().len();
    cx.bind_keys([binding]);
    cx.global_mut::<Script>().app_bindings.push(at);
}

/// The shortcuts of the `app` table that run `command`, sorted.
pub(crate) fn app_keys_for(command: &str, cx: &App) -> Vec<String> {
    let bound = &cx.global::<Script>().app_keys;
    let mut keys: Vec<String> = bound
        .iter()
        .filter(|(_, to)| *to == command)
        .map(|(keys, _)| keys.clone())
        .collect();
    keys.sort();
    keys
}

/// Call a layout's function while its panel is being drawn, adding what
/// it cost to `cost`.
pub(crate) fn call_to_draw(
    function: &Value,
    args: &[Value],
    cost: &mut DrawCost,
    cx: &mut App,
) -> Result<Value, Error> {
    with_interp(None, cx, |interp, cx| {
        cx.global_mut::<Script>().drawing = true;
        interp.set_step_limit(Some(DRAW_STEP_LIMIT));
        let started = Instant::now();
        let result = interp.call(function, args, cx);
        cost.add(DrawCost {
            calls: 1,
            steps: interp.steps(),
            time: started.elapsed(),
        });
        interp.set_step_limit(Some(STEP_LIMIT));
        cx.global_mut::<Script>().drawing = false;
        result
    })
}

/// What `:lisp-stats` shows: what drawing each panel cost the last time.
pub(crate) fn draw_cost_report(cx: &App) -> String {
    let costs = &cx.global::<Script>().draw_costs;
    let mut names: Vec<&String> = costs.keys().collect();
    names.sort();
    let ms = |cost: &DrawCost| cost.time.as_secs_f64() * 1000.0;
    let mut text = String::from(
        "What drawing each panel cost the last time: its layout's function, then\n\
         the functions of the rows of its lists that were shown, all together.\n\n",
    );
    text.push_str(&format!(
        "{:<20} {:>10} {:>9}   {:>5} {:>10} {:>9}\n",
        "panel", "steps", "ms", "rows", "steps", "ms"
    ));
    for name in names {
        let PanelCost { layout, rows } = &costs[name];
        text.push_str(&format!(
            "{name:<20} {:>10} {:>9.3}   {:>5} {:>10} {:>9.3}\n",
            layout.steps,
            ms(layout),
            rows.calls,
            rows.steps,
            ms(rows),
        ));
    }
    if costs.is_empty() {
        text.push_str("(no panel has been drawn yet)\n");
    }
    text
}

/// Lend the interpreter to `program`, with the application as its host.
fn with_interp<T>(
    origin: Option<Origin>,
    cx: &mut App,
    program: impl FnOnce(&mut Interp, &mut App) -> Result<T, Error>,
) -> Result<T, Error> {
    let script = cx.global_mut::<Script>();
    let Some(mut interp) = script.interp.take() else {
        return Err(failed("a program is already running"));
    };
    script.origin = origin;
    let result = program(&mut interp, cx);
    let script = cx.global_mut::<Script>();
    script.interp = Some(interp);
    script.origin = None;
    result
}

/// Evaluate `source` now, giving the value of its last form. There is no
/// workspace behind it, so nothing for `run` to run in: this is how the
/// init file is run.
pub fn eval(source: &str, cx: &mut App) -> Result<Value, Error> {
    with_interp(None, cx, |interp, cx| interp.eval_str(source, cx))
}

/// Run `program` now, for the workspace `origin` is, if it is one. What
/// the program says, or else what it comes to, goes to the workspace's
/// status bar; with no workspace it is kept until one asks.
fn finish(
    origin: Option<Origin>,
    cx: &mut App,
    program: impl FnOnce(&mut Interp, &mut App) -> Result<Option<String>, Error>,
) {
    let result = with_interp(origin.clone(), cx, program);
    let message = match result {
        Ok(value) => take_message(cx).or(value),
        Err(error) => Some(error.to_string()),
    };
    if let Some(message) = message {
        let shown = origin.is_some_and(|origin| {
            let show = |workspace: &mut Workspace, cx: &mut Context<Workspace>| {
                workspace.set_message(message.clone(), cx)
            };
            origin.workspace.update(cx, show).is_ok()
        });
        if !shown {
            cx.global_mut::<Script>().messages.push(message);
        }
    }
    // Whatever the program changed, panels may show it.
    cx.refresh_windows();
}

/// Run `program` for a workspace, once the workspace is done with what it
/// is doing now.
fn start(
    window: &Window,
    cx: &mut Context<Workspace>,
    program: impl FnOnce(&mut Interp, &mut App) -> Result<Option<String>, Error> + 'static,
) {
    let origin = Origin {
        window: window.window_handle(),
        workspace: cx.weak_entity(),
    };
    cx.defer(move |cx| finish(Some(origin), cx, program));
}

/// Do `work` off the main thread for the running program, then call its
/// `callback` with what `values` makes of the result. The callback runs
/// for the workspace the program was started from.
pub(crate) fn in_background<T: Send + 'static>(
    cx: &mut App,
    callback: Value,
    work: impl FnOnce() -> T + Send + 'static,
    values: impl FnOnce(T) -> Vec<Value> + 'static,
) {
    let caller = caller(cx);
    let work = cx.background_spawn(async move { work() });
    cx.spawn(async move |cx| {
        let result = work.await;
        cx.update(|cx| call_back(caller, callback, values(result), cx));
    })
    .detach();
}

/// [`in_background`] on a thread of its own, for work that may wait a
/// long time (for the project's environment, say) without holding up one
/// of the executor's threads.
pub(crate) fn on_thread<T: Send + 'static>(
    cx: &mut App,
    callback: Value,
    work: impl FnOnce() -> T + Send + 'static,
    values: impl FnOnce(T) -> Vec<Value> + 'static,
) {
    let caller = caller(cx);
    let (tx, rx) = futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    cx.spawn(async move |cx| {
        if let Ok(result) = rx.await {
            cx.update(|cx| call_back(caller, callback, values(result), cx));
        }
    })
    .detach();
}

/// Whether a program is running: it has the interpreter.
pub(crate) fn busy(cx: &App) -> bool {
    cx.global::<Script>().interp.is_none()
}

/// Who the running program is, for a function it leaves to be called
/// later.
pub(crate) fn caller(cx: &App) -> Caller {
    let script = cx.global::<Script>();
    Caller {
        origin: script.origin.clone(),
        generation: script.generation,
    }
}

/// Whether a function `caller` left is still to be called: the init file
/// has not been run over everything since, which forgot the program.
fn still_wanted(caller: &Caller, cx: &App) -> bool {
    caller.generation == cx.global::<Script>().generation
}

/// Call `callback`, a function a program left to be called later, unless
/// the program has since been forgotten.
pub(crate) fn call_back(caller: Caller, callback: Value, args: Vec<Value>, cx: &mut App) {
    if !still_wanted(&caller, cx) {
        return;
    }
    finish(caller.origin, cx, move |interp, cx| {
        interp.call(&callback, &args, cx)?;
        Ok(None)
    });
}

/// The workspace the running program was started from.
pub(crate) fn origin(cx: &App) -> Option<Origin> {
    cx.global::<Script>().origin.clone()
}

/// The workspace the running program was started from, by its id.
pub(crate) fn origin_id(cx: &App) -> Option<gpui::EntityId> {
    origin(cx).map(|origin| origin.workspace.entity_id())
}

/// Do something in the workspace the running program was started from.
/// `None` if there is none: the program is the init file, or the window
/// is gone.
pub(crate) fn in_workspace<T>(
    cx: &mut App,
    update: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) -> T,
) -> Option<T> {
    let origin = origin(cx)?;
    in_origin(&origin, cx, update)
}

/// Do something in the workspace `origin` is: one a program was started
/// from, kept for when what it asked for is done.
pub(crate) fn in_origin<T>(
    origin: &Origin,
    cx: &mut App,
    update: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) -> T,
) -> Option<T> {
    origin
        .window
        .update(cx, |_, window, cx| {
            origin
                .workspace
                .update(cx, |workspace, cx| update(workspace, window, cx))
                .ok()
        })
        .ok()
        .flatten()
}

/// The directory of the workspace the running program was started from.
pub(crate) fn project_root(cx: &App) -> Option<PathBuf> {
    let read = |workspace: &Workspace, _: &App| workspace.root().to_path_buf();
    origin(cx)?.workspace.read_with(cx, read).ok()
}

/// The environment of the project a program is running for.
pub(crate) fn project_env(cx: &App) -> Option<std::sync::Arc<crate::env::EnvCell>> {
    let read = |workspace: &Workspace, _: &App| workspace.env();
    origin(cx)?.workspace.read_with(cx, read).ok()
}

/// Evaluate `source` for a workspace: `:eval`.
pub fn eval_from(source: String, window: &Window, cx: &mut Context<Workspace>) {
    start(window, cx, move |interp, cx| {
        let value = interp.eval_str(&source, cx)?;
        Ok(Some(value.to_string()))
    });
}

/// Run a command of the user's for a workspace.
pub fn run_command(function: Value, args: Args, window: &Window, cx: &mut Context<Workspace>) {
    start(window, cx, move |interp, cx| {
        invoke(interp, cx, &function, &[], &args)?;
        Ok(None)
    });
}

/// Call an operator of the user's with the text its key was given:
/// `from` a place up `to` another, each a line and a column from 0, and
/// whether it is whole lines.
pub fn run_operator(
    function: Value,
    from: (usize, usize),
    to: (usize, usize),
    linewise: bool,
    window: &Window,
    cx: &mut Context<Workspace>,
) {
    let place = |(line, column): (usize, usize)| {
        Value::list([Value::Int(line as i64 + 1), Value::Int(column as i64 + 1)])
    };
    let kind = match linewise {
        true => Value::symbol("lines"),
        false => Value::symbol("chars"),
    };
    let values = [place(from), place(to), kind];
    start(window, cx, move |interp, cx| {
        interp.call(&function, &values, cx)?;
        Ok(None)
    });
}

/// Give a program the text of its tab to write, `:w` having been typed
/// there: the function is called with the text, as a command is.
pub fn write_scratch(
    function: Value,
    text: String,
    args: Args,
    window: &Window,
    cx: &mut Context<Workspace>,
) {
    start(window, cx, move |interp, cx| {
        invoke(interp, cx, &function, &[Value::from(text)], &args)?;
        Ok(None)
    });
}

/// Call a function a panel's layout gave a click or an input, for a
/// workspace.
pub fn call_from(function: Value, args: Vec<Value>, window: &Window, cx: &mut Context<Workspace>) {
    start(window, cx, move |interp, cx| {
        interp.call(&function, &args, cx)?;
        Ok(None)
    });
}

/// [`call_from`], with arguments made when the function is called: what
/// they tell of may have changed by then. With none, it is not called.
pub fn call_from_with(
    function: Value,
    args: impl FnOnce(&App) -> Option<Vec<Value>> + 'static,
    window: &Window,
    cx: &mut Context<Workspace>,
) {
    start(window, cx, move |interp, cx| {
        if let Some(args) = args(cx) {
            interp.call(&function, &args, cx)?;
        }
        Ok(None)
    });
}

/// Tell the programs that asked that `hook` happened. False if none did.
pub fn run_hook(
    hook: &str,
    args: Vec<Value>,
    window: &Window,
    cx: &mut Context<Workspace>,
) -> bool {
    let functions = match cx.global::<Script>().hooks.get(hook) {
        Some(functions) if !functions.is_empty() => functions.clone(),
        _ => return false,
    };
    start(window, cx, move |interp, cx| {
        for function in &functions {
            interp.call(function, &args, cx)?;
        }
        Ok(None)
    });
    true
}

/// Call what `on-filetype` gave for the type of the file just entered:
/// its extension, or its language as `(buffer-language)` names it. Each
/// function is called with the path, nil for a file with no name yet.
/// False if none was for it.
pub fn run_filetype(
    path: Option<&Path>,
    language: &str,
    window: &Window,
    cx: &mut Context<Workspace>,
) -> bool {
    let extension = path
        .and_then(|path| path.extension()?.to_str())
        .map(str::to_lowercase);
    let functions: Vec<Value> = (cx.global::<Script>().filetypes.iter())
        .filter(|(types, _)| {
            types
                .iter()
                .any(|ty| Some(ty) == extension.as_ref() || ty == language)
        })
        .map(|(_, function)| function.clone())
        .collect();
    if functions.is_empty() {
        return false;
    }
    let path = path.map_or(Value::Nil, |path| Value::from(path.display().to_string()));
    start(window, cx, move |interp, cx| {
        for function in &functions {
            interp.call(function, std::slice::from_ref(&path), cx)?;
        }
        Ok(None)
    });
    true
}

/// The function `open-with` gave for files like `path`, if any.
pub(crate) fn opener(path: &Path, cx: &App) -> Option<Value> {
    let extension = path.extension()?.to_str()?.to_lowercase();
    cx.global::<Script>().openers.get(&extension).cloned()
}

/// Call `function` with `args` for a workspace, once the workspace is
/// done with what it is doing now. What goes wrong is said in its status
/// bar.
pub(crate) fn call_later(
    function: Value,
    args: Vec<Value>,
    window: &Window,
    cx: &mut Context<Workspace>,
) {
    start(window, cx, move |interp, cx| {
        interp.call(&function, &args, cx)?;
        Ok(None)
    });
}

/// What the `keys-pending` hook is called with while a command is half
/// typed:
/// - `:tables`: the key tables the next key is looked up in, the first to
///   know it deciding: for an editor the buffer's tables and its mode
///   last, for a panel its contexts.
/// - `:keys`: the start of a binding typed so far, as `bindings` takes
///   it. Empty after a count or an operator.
/// - `:typed`: every key of the command so far (`"a2d`).
/// - `:awaiting`: `'register`, `'char`, `'text-object`, `'mark` or
///   `'flash` when the next key is not looked up but taken as it is (after
///   `"`, `f`, `di`, `m`, `s`).
pub(crate) fn pending_value(
    tables: &[&str],
    keys: &str,
    typed: &str,
    awaiting: Option<&str>,
) -> Value {
    record([
        (
            "tables",
            Value::list(tables.iter().copied().map(Value::from)),
        ),
        ("keys", Value::from(keys)),
        ("typed", Value::from(typed)),
        ("awaiting", awaiting.map_or(Value::Nil, Value::symbol)),
    ])
}

/// [`pending_value`] of an editor's half-typed command.
pub(crate) fn editor_pending(pending: &PendingKeys) -> Value {
    let mode = MODES.iter().find(|(_, mode)| *mode == pending.mode);
    let awaiting = pending.awaiting.map(|awaiting| match awaiting {
        Awaiting::Register => "register",
        Awaiting::Char => "char",
        Awaiting::TextObject => "text-object",
        Awaiting::Mark => "mark",
        Awaiting::Flash => "flash",
    });
    let mode = mode.map_or(MapMode::Normal, |(_, mode)| *mode);
    let mut tables: Vec<String> = pending
        .tables
        .iter()
        .map(|table| buffer_table_name(table, mode))
        .collect();
    tables.push(mode_name(mode).to_string());
    let tables: Vec<&str> = tables.iter().map(String::as_str).collect();
    pending_value(&tables, &pending.keys, &pending.typed, awaiting)
}

/// Tell the programs that asked what the keys typed so far wait for:
/// `pending` is a [`pending_value`], or nil when they wait for nothing.
pub fn keys_pending(pending: Value, window: &Window, cx: &mut Context<Workspace>) {
    run_hook(KEYS_PENDING, vec![pending], window, cx);
}

/// Call a command's function with `values`. While it runs, the names in
/// [`INVOCATION`] say how it was invoked; a command that runs another gets
/// them back afterwards.
fn invoke(
    interp: &mut Interp,
    host: &mut dyn Any,
    function: &Value,
    values: &[Value],
    args: &Args,
) -> Result<Value, Error> {
    let before = INVOCATION.map(|name| interp.global(name).cloned().unwrap_or(Value::Nil));
    for (name, value) in INVOCATION.iter().zip(invocation(args)) {
        interp.define(name, value);
    }
    let result = interp.call(function, values, host);
    for (name, value) in INVOCATION.iter().zip(before) {
        interp.define(name, value);
    }
    result
}

/// Run the file at `path`. What goes wrong is left as a message; what the
/// file did before that stays done. Gives whether it ran to its end.
pub fn load_file(path: &Path, cx: &mut App) -> bool {
    let result = match std::fs::read_to_string(path) {
        Ok(source) => {
            let from = Place::File(path.to_path_buf());
            cx.global_mut::<Script>()
                .loading
                .push(Loading { from, fetch: false });
            let origin = std::fs::canonicalize(path)
                .unwrap_or_else(|_| path.to_path_buf())
                .display()
                .to_string();
            let result = with_interp(None, cx, |interp, cx| {
                interp.eval_file(&source, Some(&origin), cx)
            });
            cx.global_mut::<Script>().loading.pop();
            result.map_err(|error| in_file(&path.display(), &error))
        }
        Err(error) => Err(format!("{}: {error}", path.display())),
    };
    match result {
        Ok(_) => true,
        Err(problem) => {
            cx.global_mut::<Script>().messages.push(problem);
            false
        }
    }
}

/// What went wrong in the file at `path`, with where.
pub(crate) fn in_file(path: &impl std::fmt::Display, error: &Error) -> String {
    match error.span {
        // path:line:column: the form editors and terminals jump to.
        Some(_) => format!("{path}:{error}"),
        None => format!("{path}: {error}"),
    }
}

/// Run the init file at `path`, if there is one. Everything programs did
/// before is forgotten first, as [`reset_all`] says, so that the editor
/// is as the file makes it, whatever it made of it last time. Asked while
/// a program runs (`(run "workspace.reload_init")`), this is done once
/// the program is done.
pub fn run_init(path: &Path, cx: &mut App) -> bool {
    if busy(cx) {
        let path = path.to_path_buf();
        let there = path.is_file();
        cx.defer(move |cx| {
            run_init(&path, cx);
        });
        return there;
    }
    reset_all(cx);
    if !path.is_file() {
        return false;
    }
    cx.global_mut::<Script>().init_file = Some(path.to_path_buf());
    let before = cx.global::<Script>().messages.len();
    cx.global_mut::<Script>().init_said_from = Some(before);
    let finished = load_file(path, cx);
    let script = cx.global_mut::<Script>();
    script.init_said_from = None;
    script.init_finished = finished;
    script.init_ran = true;
    script.init_messages = script.messages.get(before..).unwrap_or_default().to_vec();
    true
}

/// Whether the init file last ran to its end: then every `use` in it
/// was given.
pub(crate) fn init_finished(cx: &App) -> bool {
    cx.global::<Script>().init_finished
}

/// Whether an init file ran, since everything was last reset, and
/// stopped part way.
pub(crate) fn init_stopped(cx: &App) -> bool {
    let script = cx.global::<Script>();
    script.init_ran && !script.init_finished
}

/// Run `init.mlisp` from the configuration directory, and say which file
/// that was, if there was one.
pub fn load_init(cx: &mut App) -> Option<PathBuf> {
    let path = init_file_in(&crate::config_dir()?);
    run_init(&path, cx).then_some(path)
}

/// The init file of the configuration directory `dir`: `init.mlisp`, or
/// `init.lisp` where only that is there, as it was named before.
pub fn init_file_in(dir: &Path) -> PathBuf {
    let path = dir.join("init.mlisp");
    let old = dir.join("init.lisp");
    if !path.is_file() && old.is_file() {
        old
    } else {
        path
    }
}

/// Run the init file again: the one that was run before, or the one that
/// has since been written in the configuration directory.
pub fn reload_init(cx: &mut App) -> Option<PathBuf> {
    match cx.global::<Script>().init_file.clone() {
        Some(path) => run_init(&path, cx).then_some(path),
        None => load_init(cx),
    }
}

/// The configuration directory: the init file's that was run, or else
/// the one it is looked for in.
pub(crate) fn config_dir(cx: &App) -> Option<PathBuf> {
    let init = cx.global::<Script>().init_file.as_deref();
    init.and_then(Path::parent)
        .map(Path::to_path_buf)
        .or_else(crate::config_dir)
}

/// The init file: the one that was run, or else the one there is to be
/// in the configuration directory.
pub(crate) fn init_file(cx: &App) -> Option<PathBuf> {
    match &cx.global::<Script>().init_file {
        Some(path) => Some(path.clone()),
        None => crate::config_dir().map(|dir| init_file_in(&dir)),
    }
}

/// The last thing programs had to say since this was last asked.
pub fn take_message(cx: &mut App) -> Option<String> {
    cx.global_mut::<Script>().messages.drain(..).next_back()
}

/// The terminal a program names by its number, as `function` was given it.
fn terminal_arg(
    call: &mut Call<'_>,
    id: &Value,
    function: &str,
) -> Result<gpui::Entity<crate::terminal::TermView>, Error> {
    let id = id.as_int()?;
    let cx = app(call)?;
    let found = origin(cx).and_then(|origin| {
        let find = |workspace: &Workspace, _: &App| {
            u64::try_from(id)
                .ok()
                .and_then(|id| workspace.terminal_by_id(id))
        };
        origin.workspace.read_with(cx, find).ok().flatten()
    });
    found.ok_or_else(|| failed(format!("{function}: there is no terminal {id}")))
}

/// Where the file a program names is: `gh:owner/repo/path@ref` on
/// GitHub; a path from the top, or from home as `~/`; or else beside the
/// file being loaded, or in the configuration directory.
fn place(given: &str, cx: &App) -> Result<Place, Error> {
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    let given = match given.strip_prefix("~/").zip(home()) {
        Some((rest, home)) => home.join(rest).display().to_string(),
        None if given == "~" => {
            home().map_or_else(|| given.to_string(), |home| home.display().to_string())
        }
        None => given.to_string(),
    };
    let given = given.as_str();
    Ok(
        match (
            given.strip_prefix("gh:"),
            cx.global::<Script>().loading.last(),
        ) {
            (Some(spec), _) => Place::GitHub(GitHubFile::parse(spec).map_err(failed)?),
            _ if Path::new(given).is_absolute() => Place::File(PathBuf::from(given)),
            (
                None,
                Some(Loading {
                    from: Place::GitHub(file),
                    ..
                }),
            ) => Place::GitHub(file.beside(given).map_err(failed)?),
            (
                None,
                Some(Loading {
                    from: Place::File(file),
                    ..
                }),
            ) => Place::File(file.parent().unwrap_or(Path::new("")).join(given)),
            (None, None) => match crate::config_dir() {
                Some(dir) => Place::File(dir.join(given)),
                None => return Err(failed(format!("{given}: beside what?"))),
            },
        },
    )
}

/// Where a directory or file on this computer that a program names is,
/// as [`place`] finds it.
pub(crate) fn local_path(given: &str, cx: &App) -> Result<PathBuf, Error> {
    match place(given, cx)? {
        Place::File(path) => Ok(path),
        Place::GitHub(file) => Err(failed(format!(
            "{given}: only a file can be beside {file}, not a directory"
        ))),
    }
}

/// Run `source`, the text of what `loading` names, `origin` being the
/// file for its module; in `user` if `in_user`, else in the module of the
/// code that asks. What went wrong in the file is the inner error.
fn run_loaded(
    call: &mut Call<'_>,
    loading: Loading,
    source: &str,
    origin: &str,
    in_user: bool,
) -> Result<Result<Value, Error>, Error> {
    app(call)?.global_mut::<Script>().loading.push(loading);
    let result = if in_user {
        call.interp.eval_user_file(source, Some(origin), call.host)
    } else {
        call.interp.eval_file(source, Some(origin), call.host)
    };
    // Taken off before anything else can go wrong, so what runs after
    // is not taken to be in this file.
    if let Ok(cx) = call.host::<App>() {
        cx.global_mut::<Script>().loading.pop();
    }
    Ok(result)
}

/// The file on this computer being loaded, if one is.
pub(crate) fn loading_path(cx: &App) -> Option<PathBuf> {
    match &cx.global::<Script>().loading.last()?.from {
        Place::File(path) => Some(path.clone()),
        Place::GitHub(_) => None,
    }
}

/// Do `then` as if the file `path` were being loaded: what it names is
/// found from there, as it would be had it been done then.
pub(crate) fn as_if_loading<T>(
    call: &mut Call<'_>,
    path: Option<PathBuf>,
    then: impl FnOnce(&mut Call<'_>) -> T,
) -> Result<T, Error> {
    let Some(path) = path else {
        return Ok(then(call));
    };
    let loading = Loading {
        from: Place::File(path),
        fetch: false,
    };
    app(call)?.global_mut::<Script>().loading.push(loading);
    let result = then(call);
    if let Ok(cx) = call.host::<App>() {
        cx.global_mut::<Script>().loading.pop();
    }
    Ok(result)
}

/// The functions added to `hook`, the first first.
pub(crate) fn hook_functions(hook: &str, cx: &App) -> Vec<Value> {
    cx.global::<Script>()
        .hooks
        .get(hook)
        .cloned()
        .unwrap_or_default()
}

/// Take `functions` out of what is called on `hook`.
pub(crate) fn remove_hooks(hook: &str, functions: &[Value], cx: &mut App) {
    if let Some(added) = cx.global_mut::<Script>().hooks.get_mut(hook) {
        added.retain(|function| !functions.contains(function));
    }
}

/// How many have been said to do `thing`: see [`set_owner`].
pub(crate) fn owner_count(thing: &Thing, cx: &App) -> usize {
    cx.global::<Script>().owners.get(thing).map_or(0, Vec::len)
}

/// Say that `source` did `thing` last, for what is done for another, as
/// a plugin's stand-ins are: in place of who was said to since there
/// were `before` of them, as [`owner_count`] gave.
pub(crate) fn set_owner(thing: Thing, before: usize, source: Source, cx: &mut App) {
    let owners = cx.global_mut::<Script>().owners.entry(thing).or_default();
    owners.truncate(before);
    owners.push(source);
}

/// The language of the tab up in the window the program was started
/// from, as the status bar names it.
pub(crate) fn active_language(cx: &App) -> Option<String> {
    let origin = origin(cx)?;
    let read = |workspace: &Workspace, cx: &App| {
        Some(
            workspace
                .active_editor()?
                .read(cx)
                .language_name()
                .to_string(),
        )
    };
    origin.workspace.read_with(cx, read).ok().flatten()
}

/// Say that the tab up in `workspace` is of `language`, or that there is
/// none: see [`languages_up`].
pub(crate) fn set_language_up(workspace: gpui::EntityId, language: Option<&str>, cx: &mut App) {
    let up = &cx.global::<Script>().languages_up;
    if up.get(&workspace).map(String::as_str) == language {
        return;
    }
    let up = &mut cx.global_mut::<Script>().languages_up;
    match language {
        Some(language) => up.insert(workspace, language.to_string()),
        None => up.remove(&workspace),
    };
}

/// Whether the plugin called `name` was loaded when everything was last
/// reset, before the init file ran again.
pub(crate) fn was_loaded(name: &str, cx: &App) -> bool {
    cx.global::<Script>().loaded_before.contains(name)
}

/// How many things programs have said, to be given to
/// [`forget_said_again`].
pub(crate) fn said_count(cx: &App) -> usize {
    cx.global::<Script>().messages.len()
}

/// Of what was said since there were `before` things said, forget what
/// the init file said already, as it ran or, while it runs, so far: what
/// is done again, as a plugin put off is used then, need not say it
/// twice.
pub(crate) fn forget_said_again(before: usize, cx: &mut App) {
    let script = cx.global_mut::<Script>();
    let before = before.min(script.messages.len());
    let new = script.messages.split_off(before);
    let init = match script.init_said_from {
        Some(from) => script.messages.get(from..).unwrap_or_default(),
        None => &script.init_messages,
    };
    let kept: Vec<String> = new
        .into_iter()
        .filter(|said| !init.contains(said))
        .collect();
    script.messages.extend(kept);
}

/// The command `keys` run in `table`, as `bind` names the table and the
/// keys: `None` if they run none, or the table is not there.
pub(crate) fn bound_command(table: &Value, keys: &str, cx: &App) -> Option<String> {
    let keymap = &cx.global::<VimGlobal>().0.keymap;
    match self::table(table, cx).ok()? {
        Table::Mode(mode) => keymap.command(mode, keys).map(str::to_string),
        Table::Buffer(table, mode) => keymap
            .command_in(Some(&table), mode, keys)
            .map(str::to_string),
        Table::Panel(panel) => cx
            .global::<PanelKeymaps>()
            .command(&panel, keys)
            .map(str::to_string),
        Table::App => cx.global::<Script>().app_keys.get(keys).cloned(),
    }
}

/// Forget that `source` did `thing`, if it was the last said to.
pub(crate) fn forget_owner(thing: &Thing, source: &Source, cx: &mut App) {
    let owners = &mut cx.global_mut::<Script>().owners;
    if let Some(sources) = owners.get_mut(thing) {
        if sources.last() == Some(source) {
            sources.pop();
        }
        if sources.is_empty() {
            owners.remove(thing);
        }
    }
}

/// The languages of the tabs up, as they were when each was entered: in
/// the window the program was started from, or, for the init file, which
/// no window starts, in every window.
pub(crate) fn languages_up(cx: &App) -> Vec<String> {
    let up = &cx.global::<Script>().languages_up;
    let workspaces: Vec<gpui::EntityId> = match origin_id(cx) {
        Some(origin) => vec![origin],
        None => (crate::workspace::all(cx).iter())
            .map(|(_, workspace)| workspace.entity_id())
            .collect(),
    };
    workspaces
        .iter()
        .filter_map(|workspace| up.get(workspace).cloned())
        .collect()
}

/// Run a plugin's file, at `path`: see [`run_loaded`].
pub(crate) fn run_file(
    call: &mut Call<'_>,
    path: &Path,
    source: &str,
    origin: &str,
    in_user: bool,
) -> Result<Result<Value, Error>, Error> {
    let fetch = app(call)?
        .global::<Script>()
        .loading
        .iter()
        .any(|loading| loading.fetch);
    let loading = Loading {
        from: Place::File(path.to_path_buf()),
        fetch,
    };
    run_loaded(call, loading, source, origin, in_user)
}

/// The file being loaded, if one is.
pub(crate) fn loading_file(cx: &App) -> Option<String> {
    let loading = cx.global::<Script>().loading.last()?;
    Some(loading.from.to_string())
}

/// Say `message` once the program is done, as the init file's problems
/// are said.
pub(crate) fn tell(cx: &mut App, message: String) {
    cx.global_mut::<Script>().messages.push(message);
}

fn failed(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Raised, message)
}

/// A mode, panel or option as a program writes it: `'name`, `:name` or
/// `"name"`.
fn name(value: &Value) -> Result<String, Error> {
    match value {
        Value::Symbol(name) | Value::Keyword(name) => Ok(name.name().to_string()),
        Value::Str(name) => Ok(name.to_string()),
        other => Err(Error::new(
            ErrorKind::Type,
            format!("expected a name, got {other}"),
        )),
    }
}

/// Keys are bound in an editor mode, in a table of buffers' own for a
/// mode, in a panel, or for the whole window.
enum Table {
    Mode(MapMode),
    Buffer(String, MapMode),
    Panel(String),
    App,
}

fn mode_name(mode: MapMode) -> &'static str {
    MODES
        .iter()
        .find(|(_, other)| *other == mode)
        .map_or("normal", |(name, _)| name)
}

/// What a program calls a buffers' table in a mode: `listing` in normal
/// mode, `listing.insert` in insert mode.
fn buffer_table_name(table: &str, mode: MapMode) -> String {
    match mode {
        MapMode::Normal => table.to_string(),
        other => format!("{table}.{}", mode_name(other)),
    }
}

/// The buffers' table `name` is, and its mode.
fn buffer_table(name: &str, cx: &App) -> Option<(String, MapMode)> {
    let keymap = &cx.global::<VimGlobal>().0.keymap;
    if keymap.has_table(name) {
        return Some((name.to_string(), MapMode::Normal));
    }
    let (table, mode) = name.rsplit_once('.')?;
    let (_, mode) = MODES.iter().find(|(other, _)| *other == mode)?;
    keymap.has_table(table).then(|| (table.to_string(), *mode))
}

/// The table `value` names.
fn table(value: &Value, cx: &App) -> Result<Table, Error> {
    let name = name(value)?;
    let panels = cx.global::<UserPanels>();
    if let Some((_, mode)) = MODES.iter().find(|(mode, _)| *mode == name) {
        Ok(Table::Mode(*mode))
    } else if name == APP_TABLE {
        Ok(Table::App)
    } else if let Some((table, mode)) = buffer_table(&name, cx) {
        Ok(Table::Buffer(table, mode))
    } else if panels.has_context(&name) {
        Ok(Table::Panel(name))
    } else {
        let modes: Vec<&str> = MODES.iter().map(|(mode, _)| *mode).collect();
        let panels: Vec<&str> = panels.names().collect();
        let mut buffers: Vec<&str> = cx.global::<VimGlobal>().0.keymap.table_names().collect();
        buffers.sort();
        let buffers = match buffers.is_empty() {
            true => String::new(),
            false => format!(" a table of defkeys ({}),", buffers.join(" ")),
        };
        Err(failed(format!(
            "{name} is neither a mode ({}), {APP_TABLE},{buffers} nor a panel ({})",
            modes.join(" "),
            panels.join(" ")
        )))
    }
}

/// The tables `value` names: one name, or a list of them.
fn tables(value: &Value, cx: &App) -> Result<Vec<Table>, Error> {
    let names = match value {
        Value::Pair(_) => value.to_vec()?,
        one => vec![one.clone()],
    };
    names.iter().map(|name| table(name, cx)).collect()
}

/// A time a program gives in milliseconds.
/// A table as `bind` names it.
fn table_label(table: &Table) -> String {
    match table {
        Table::Mode(mode) => mode_name(*mode).to_string(),
        Table::Buffer(table, mode) => buffer_table_name(table, *mode),
        Table::Panel(panel) => panel.clone(),
        Table::App => APP_TABLE.to_string(),
    }
}

/// Keys as a table's bindings are listed: vim's notation, written one
/// way (`<Space>f`), or the window system's for the `app` table.
fn key_label(table: &Table, keys: &str) -> String {
    match table {
        Table::App => keys.to_string(),
        _ => format_keys(&parse_keys(keys)),
    }
}

/// The key `keys` in the table `table`, as `bind` gives them: what it
/// remembers who bound. The first table, where `table` names several.
pub(crate) fn key_thing(table: &Value, keys_value: &Value, cx: &App) -> Result<Thing, Error> {
    let keys = keys(keys_value)?;
    let tables = tables(table, cx)?;
    let table = tables
        .first()
        .ok_or_else(|| failed(format!("{table} names no key table")))?;
    Ok(Thing::Key(table_label(table), key_label(table, keys)))
}

fn milliseconds(value: &Value) -> Result<Duration, Error> {
    Duration::try_from_secs_f64(value.as_float()? / 1000.)
        .map_err(|_| failed(format!("{value} is no time to wait, in milliseconds")))
}

/// An option that is on or off.
/// Lines to keep about the cursor, as `scroll-off` takes them: 999 or so
/// keeps it in the middle, as in vim.
fn scroll_off(value: &Value) -> Result<usize, Error> {
    match value.as_int()? {
        n @ 0..=999 => Ok(n as usize),
        _ => Err(failed(format!("{value} is no number of lines to keep"))),
    }
}

/// The cells of a line, as `text-width` takes them.
fn text_width(value: &Value) -> Result<usize, Error> {
    match value.as_int()? {
        n @ 1..=1000 => Ok(n as usize),
        _ => Err(failed(format!("{value} is no width for a line of text"))),
    }
}

/// The columns `color-column` marks: one, a list of them, or nil for none.
fn columns(value: &Value) -> Result<Vec<usize>, Error> {
    let column = |value: &Value| match value.as_int()? {
        n @ 1..=999 => Ok(n as usize),
        _ => Err(failed(format!("{value} is no column"))),
    };
    match value {
        Value::Nil => Ok(Vec::new()),
        Value::Pair(_) => value.to_vec()?.iter().map(column).collect(),
        one => Ok(vec![column(one)?]),
    }
}

/// The kinds of code action `code-actions-on-save` takes: one, as
/// `"source.organizeImports"`, a list of them, or nil for none.
fn action_kinds(value: &Value) -> Result<Vec<String>, Error> {
    let kind = |value: &Value| value.as_str().map(str::to_string);
    match value {
        Value::Nil => Ok(Vec::new()),
        Value::Pair(_) => value.to_vec()?.iter().map(kind).collect(),
        one => Ok(vec![kind(one)?]),
    }
}

/// Columns to a tab, as `tab-width` takes them.
fn tab_width(value: &Value) -> Result<usize, Error> {
    match value.as_int()? {
        n @ 1..=16 => Ok(n as usize),
        _ => Err(failed(format!("{value} is no width for a tab"))),
    }
}

fn no_buffer_option(option: &str) -> Error {
    failed(format!(
        "{option} is not an option a tab has its own of \
         (tab-width relative-number format-on-save code-actions-on-save format-on-type \
         auto-pairs scroll-off cursor-line color-column wrap text-width inlay-hints code-lens \
         semantic-tokens document-colors linked-editing indent-guides whitespace \
         sticky-scroll injections git-gutter ligatures)"
    ))
}

/// Change the tab up, for `set-buffer-option` and the like.
fn on_buffer(
    cx: &mut App,
    function: &str,
    change: Box<dyn FnOnce(&mut crate::editor::Editor)>,
) -> Result<Value, Error> {
    let done = in_workspace(cx, |workspace, _, cx| {
        let editor = workspace.active_editor()?.clone();
        editor.update(cx, |editor, cx| {
            change(editor);
            editor.sync_injections(cx);
            cx.notify();
        });
        Some(())
    });
    match done.flatten() {
        Some(()) => Ok(Value::Nil),
        None => Err(failed(format!("{function}: there is no tab up"))),
    }
}

/// A font size, in points.
fn font_size(value: &Value) -> Result<f32, Error> {
    match value.as_float()? {
        size if size > 0. => Ok(size as f32),
        _ => Err(failed(format!("{value} is no size for a font"))),
    }
}

/// A font's family, or nil for none.
fn font_family(value: &Value) -> Result<Option<SharedString>, Error> {
    Ok(match value {
        Value::Nil => None,
        family => Some(SharedString::from(family.as_str()?.to_string())),
    })
}

/// Where a terminal opens, as the option terminal-split and
/// open-terminal's :split say it: a pane split off 'down or 'right, or a
/// tab of the pane being edited for nil.
fn terminal_split(value: &Value) -> Result<Option<crate::pane::Axis>, Error> {
    use crate::pane::Axis;
    match value {
        Value::Nil => Ok(None),
        value => {
            let ways = [("down", Axis::Column), ("right", Axis::Row)];
            crate::panel::choice("terminal-split", value, &ways).map(Some)
        }
    }
}

/// A row's height as a multiple of the font size, from 1 to 4; nil for
/// `default`.
fn line_height(value: &Value, default: f32) -> Result<f32, Error> {
    match value {
        Value::Nil => Ok(default),
        value => match value.as_float()? {
            height if (1.0..=4.0).contains(&height) => Ok(height as f32),
            _ => Err(failed(format!("{value} is no line height (1 to 4)"))),
        },
    }
}

/// A weight from 100 to 900, or its name (`'bold`); nil for normal.
fn font_weight(value: &Value) -> Result<FontWeight, Error> {
    let named = |name: &str| match name {
        "thin" => Some(FontWeight::THIN),
        "extra-light" => Some(FontWeight::EXTRA_LIGHT),
        "light" => Some(FontWeight::LIGHT),
        "normal" => Some(FontWeight::NORMAL),
        "medium" => Some(FontWeight::MEDIUM),
        "semibold" => Some(FontWeight::SEMIBOLD),
        "bold" => Some(FontWeight::BOLD),
        "extra-bold" => Some(FontWeight::EXTRA_BOLD),
        "black" => Some(FontWeight::BLACK),
        _ => None,
    };
    let weight = match value {
        Value::Nil => Some(FontWeight::NORMAL),
        Value::Int(_) | Value::Float(_) => {
            let weight = value.as_float()?;
            (100.0..=900.0)
                .contains(&weight)
                .then_some(FontWeight(weight as f32))
        }
        value => named(&name(value)?),
    };
    weight.ok_or_else(|| {
        failed(format!(
            "{value} is no font weight (100 to 900, thin extra-light light normal medium semibold bold extra-bold black)"
        ))
    })
}

/// OpenType features: a list of tags (`"ss01"`, turned on) and pairs of a
/// tag and its value (`("calt" 0)`, `("cv01" 2)`, `("calt" false)`, or as
/// `cons` makes them).
fn font_features(value: &Value) -> Result<Vec<(String, u32)>, Error> {
    let tag = |value: &Value| {
        let tag = value.as_str()?;
        match tag.len() == 4 && tag.bytes().all(|b| b.is_ascii_graphic()) {
            true => Ok(tag.to_string()),
            false => Err(failed(format!("{value} is no OpenType feature tag"))),
        }
    };
    let setting = |value: &Value| match value {
        Value::Bool(on) => Ok(*on as u32),
        Value::Int(n @ 0..=65535) => Ok(*n as u32),
        other => Err(failed(format!("{other} is no value for a feature"))),
    };
    let feature = |value: &Value| match value {
        Value::Str(_) => Ok((tag(value)?, 1)),
        Value::Pair(pair) => {
            // `("cv01" 2)`, or `(cons "cv01" 2)`.
            let rest = match &pair.cdr {
                Value::Pair(rest) if matches!(rest.cdr, Value::Nil) => &rest.car,
                rest => rest,
            };
            Ok((tag(&pair.car)?, setting(rest)?))
        }
        other => Err(failed(format!("{other} is no font feature"))),
    };
    match value {
        Value::Nil => Ok(Vec::new()),
        list => list.to_vec()?.iter().map(feature).collect(),
    }
}

/// Font families: one, a list of them, or nil for none.
fn font_fallbacks(value: &Value) -> Result<Vec<SharedString>, Error> {
    let family = |value: &Value| Ok(SharedString::from(value.as_str()?.to_string()));
    match value {
        Value::Nil => Ok(Vec::new()),
        Value::Pair(_) => value.to_vec()?.iter().map(family).collect(),
        one => Ok(vec![family(one)?]),
    }
}

fn flag(value: &Value) -> Result<bool, Error> {
    match value {
        Value::Bool(on) => Ok(*on),
        Value::Nil => Ok(false),
        other => Err(Error::new(
            ErrorKind::Type,
            format!("expected true or false, got {other}"),
        )),
    }
}

/// Keys as a program writes them, in vim notation.
fn keys(value: &Value) -> Result<&str, Error> {
    match value.as_str()? {
        "" => Err(failed("no keys to bind")),
        keys => Ok(keys),
    }
}

/// A binding in the `app` table. Its keys are written as the window
/// system has them: `cmd-p`, `cmd-shift-f`.
fn app_binding(keys: &str, action: Box<dyn Action>, cx: &App) -> Result<KeyBinding, Error> {
    // Under the workspace, so in an editor and in every panel.
    let context = KeyBindingContextPredicate::parse("Workspace").ok();
    KeyBinding::load(keys, action, context.map(Rc::new), false, None, cx).map_err(|_| {
        failed(format!(
            "{keys:?} is no shortcut: in {APP_TABLE} they are written like cmd-shift-p"
        ))
    })
}

/// The application, for a function that changes it or reads from it.
pub(crate) fn app<'a>(call: &'a mut Call<'_>) -> Result<&'a mut App, Error> {
    let cx = call.host::<App>()?;
    if cx.global::<Script>().drawing {
        return Err(failed(
            "a layout can only describe its panel, not do anything else",
        ));
    }
    Ok(cx)
}

fn define_functions(interp: &mut Interp) {
    // (bind table keys command)
    interp.define_native("bind", 3, |call, args| {
        let (keys, command) = (keys(&args[1])?, args[2].as_str()?);
        let cx = app(call)?;
        let known = cx.global::<Commands>().get(command).is_some()
            || med_vim::command_names().any(|name| name == command);
        if !known {
            return Err(failed(format!("there is no command {command}")));
        }
        let tables = tables(&args[0], cx)?;
        for table in &tables {
            let thing = Thing::Key(table_label(table), key_label(table, keys));
            note_owner(call, thing)?;
        }
        let cx = app(call)?;
        for table in tables {
            match table {
                Table::Mode(mode) => {
                    let keymap = &mut cx.global_mut::<VimGlobal>().0.keymap;
                    keymap.bind(mode, keys, command);
                }
                Table::Buffer(table, mode) => {
                    let keymap = &mut cx.global_mut::<VimGlobal>().0.keymap;
                    keymap.bind_in(Some(&table), mode, keys, command);
                }
                Table::Panel(panel) => {
                    cx.global_mut::<PanelKeymaps>().bind(&panel, keys, command);
                }
                Table::App => {
                    let action = RunCommand(SharedString::from(command.to_string()));
                    let binding = app_binding(keys, Box::new(action), cx)?;
                    bind_app_key(binding, cx);
                    let bound = &mut cx.global_mut::<Script>().app_keys;
                    bound.insert(keys.to_string(), command.to_string());
                }
            }
        }
        Ok(Value::Nil)
    });

    // (bind-keys mode keys other-keys): vim's :map.
    interp.define_native("bind-keys", 3, |call, args| {
        let (keys, to) = (keys(&args[1])?, keys(&args[2])?);
        let tables = tables(&args[0], app(call)?)?;
        for table in &tables {
            if matches!(table, Table::Mode(_) | Table::Buffer(..)) {
                note_owner(call, Thing::Key(table_label(table), key_label(table, keys)))?;
            }
        }
        let cx = app(call)?;
        for table in tables {
            match table {
                Table::Mode(mode) => {
                    let keymap = &mut cx.global_mut::<VimGlobal>().0.keymap;
                    keymap.bind_keys(mode, keys, to);
                }
                Table::Buffer(table, mode) => {
                    let keymap = &mut cx.global_mut::<VimGlobal>().0.keymap;
                    keymap.bind_keys_in(Some(&table), mode, keys, to);
                }
                Table::Panel(panel) => {
                    return Err(failed(format!(
                        "keys stand for other keys only in an editor mode, not in {panel}"
                    )));
                }
                Table::App => {
                    return Err(failed(format!(
                        "keys stand for other keys only in an editor mode, not in {APP_TABLE}"
                    )));
                }
            }
        }
        Ok(Value::Nil)
    });

    // (defkeys name): a table of keys for buffers to be in, looked up
    // before the mode's: `name` in normal mode, `name.visual`,
    // `name.operator` and `name.insert` in the others. A buffer is put in
    // it with `set-buffer-keys`.
    interp.define_native("defkeys", 1, |call, args| {
        let given = name(&args[0])?;
        let cx = app(call)?;
        let taken = MODES.iter().any(|(mode, _)| *mode == given)
            || given == APP_TABLE
            || cx.global::<UserPanels>().has_context(&given);
        if given.is_empty() || given.contains('.') || given.contains(char::is_whitespace) {
            return Err(failed(format!("{given:?} is no name for a table of keys")));
        }
        if taken {
            return Err(failed(format!("{given} is a table of keys already")));
        }
        cx.global_mut::<VimGlobal>().0.keymap.define_table(&given);
        Ok(Value::from(given))
    });

    // (set-buffer-keys tables): the tab up looks keys up in these tables
    // of `defkeys`, the first first, before its mode's; nil for none.
    interp.define_native("set-buffer-keys", 1, |call, args| {
        let names = match &args[0] {
            Value::Nil => Vec::new(),
            Value::Pair(_) => args[0].to_vec()?,
            one => vec![one.clone()],
        };
        let names = names.iter().map(name).collect::<Result<Vec<_>, _>>()?;
        let cx = app(call)?;
        let keymap = &cx.global::<VimGlobal>().0.keymap;
        if let Some(unknown) = names.iter().find(|name| !keymap.has_table(name)) {
            return Err(failed(format!("{unknown} is no table of defkeys")));
        }
        let set = in_workspace(cx, |workspace, _, cx| {
            let editor = workspace.active_editor()?.clone();
            editor.update(cx, |editor, _| editor.vim.tables = names);
            Some(())
        });
        match set.flatten() {
            Some(()) => Ok(Value::Nil),
            None => Err(failed("set-buffer-keys: there is no tab up")),
        }
    });

    // (buffer-keys): the tables the tab up looks keys up in first.
    interp.define_native("buffer-keys", 0, |call, _| {
        let cx = app(call)?;
        let tables = origin(cx).and_then(|origin| {
            let read = |workspace: &Workspace, cx: &App| {
                Some(workspace.active_editor()?.read(cx).vim.tables.clone())
            };
            origin.workspace.read_with(cx, read).ok().flatten()
        });
        Ok(Value::list(
            tables.unwrap_or_default().into_iter().map(Value::from),
        ))
    });

    // (unbind table keys): whether there was anything to remove.
    interp.define_native("unbind", 2, |call, args| {
        let keys = keys(&args[1])?;
        let cx = app(call)?;
        let mut removed = false;
        for table in tables(&args[0], cx)? {
            removed |= match table {
                Table::Mode(mode) => cx.global_mut::<VimGlobal>().0.keymap.unbind(mode, keys),
                Table::Buffer(table, mode) => {
                    let keymap = &mut cx.global_mut::<VimGlobal>().0.keymap;
                    keymap.unbind_in(Some(&table), mode, keys)
                }
                Table::Panel(panel) => cx.global_mut::<PanelKeymaps>().unbind(&panel, keys),
                Table::App => {
                    let bound = cx.global_mut::<Script>().app_keys.remove(keys).is_some();
                    if bound {
                        let binding = app_binding(keys, Box::new(NoAction), cx)?;
                        bind_app_key(binding, cx);
                    }
                    bound
                }
            };
        }
        Ok(Value::Bool(removed))
    });

    // (commands): every command there is, each `(:name :description :ex
    // :keys :argument :engine)`: what it says of itself, the names the
    // command line knows it by besides its own, the shortest first, and
    // the keys bound to it, each `(:table :keys)`, as `:help` lists them.
    // `:argument` is `file` or `command` for one the command line
    // completes an argument of. The vim engine's own (`motion.left`) come
    // last, with `:engine` true: keys run them, `run` and the command
    // line cannot, and they say nothing of themselves.
    interp.define_native("commands", 0, |call, _| {
        Ok(crate::help::commands(app(call)?))
    });

    // (bindings table [keys]): the keys that can come after `keys` in a
    // mode's table or a panel's, or with no keys the first key of every
    // binding, in the order of their notation. Each is `(:key :keys
    // :command :description :to :prefix)`: the key and the keys with it,
    // the command they are bound to with what it says of itself (nil for
    // the vim engine's own) or else the keys they stand for, and whether
    // longer bindings go on from there.
    interp.define_native("bindings", Arity::between(1, 2), |call, args| {
        let typed = match args.get(1) {
            None | Some(Value::Nil) => String::new(),
            Some(keys) => format_keys(&parse_keys(keys.as_str()?)),
        };
        let cx = app(call)?;
        let next: Vec<NextKey<Bound>> = match table(&args[0], cx)? {
            Table::Mode(mode) => cx.global::<VimGlobal>().0.keymap.next_keys(mode, &typed),
            Table::Buffer(table, mode) => {
                let keymap = &cx.global::<VimGlobal>().0.keymap;
                keymap.next_keys_in(Some(&table), mode, &typed)
            }
            Table::Panel(panel) => {
                let next = cx.global::<PanelKeymaps>().next_keys(&panel, &typed);
                let command = |command: &SharedString| Bound::Command(command.to_string());
                next.into_iter()
                    .map(|next| NextKey {
                        key: next.key,
                        value: next.value.map(command),
                        prefix: next.prefix,
                    })
                    .collect()
            }
            Table::App => {
                return Err(failed(format!(
                    "the shortcuts in {APP_TABLE} are the window system's, and cannot be listed"
                )));
            }
        };
        let commands = cx.global::<Commands>();
        let text = |text: Option<&str>| text.map_or(Value::Nil, Value::from);
        Ok(Value::list(next.iter().map(|next| {
            let key = format_keys(std::slice::from_ref(&next.key));
            let (command, to) = match &next.value {
                Some(Bound::Command(command)) => (Some(command.as_str()), None),
                Some(Bound::Keys(keys)) => (None, Some(format_keys(keys))),
                None => (None, None),
            };
            let known = command.and_then(|command| commands.get(command));
            record([
                ("key", Value::from(key.as_str())),
                ("keys", Value::from(format!("{typed}{key}"))),
                ("command", text(command)),
                (
                    "description",
                    text(known.map(|known| known.description.as_ref())),
                ),
                ("to", text(to.as_deref())),
                ("prefix", Value::Bool(next.prefix)),
            ])
        })))
    });

    // (after milliseconds function): call the function, with nothing,
    // once that long from now. What it gives is for `cancel`.
    interp.define_native("after", 2, |call, args| {
        let delay = milliseconds(&args[0])?;
        if !matches!(args[1], Value::Fn(_) | Value::Native(_)) {
            return Err(Error::new(
                ErrorKind::Type,
                format!("expected a function, got {}", args[1]),
            ));
        }
        let callback = args[1].clone();
        let cx = app(call)?;
        let caller = caller(cx);
        let script = cx.global_mut::<Script>();
        script.last_timer += 1;
        let id = script.last_timer;
        let timer = cx.background_executor().timer(delay);
        let task = cx.spawn(async move |cx| {
            timer.await;
            cx.update(|cx| {
                // No longer one to cancel.
                if let Some(task) = cx.global_mut::<Script>().timers.remove(&id) {
                    task.detach();
                }
                call_back(caller, callback, Vec::new(), cx);
            });
        });
        cx.global_mut::<Script>().timers.insert(id, task);
        Ok(Value::Int(id))
    });

    // (cancel timer): do not call what `after` was to call. Whether it
    // was still to be called; nil is a timer that never was.
    interp.define_native("cancel", 1, |call, args| {
        let id = match &args[0] {
            Value::Nil => return Ok(Value::Bool(false)),
            timer => timer.as_int()?,
        };
        let timers = &mut app(call)?.global_mut::<Script>().timers;
        Ok(Value::Bool(timers.remove(&id).is_some()))
    });

    // (set-option name value)
    interp.define_native("set-option", 2, |call, args| {
        let (option, value) = (name(&args[0])?, &args[1]);
        let cx = app(call)?;
        keep_options(cx);
        let settings = cx.global_mut::<Settings>();
        match option.as_str() {
            "font-size" => settings.font_size = font_size(value)?,
            // The rest's, the theme's `rem`: nil for the theme's.
            "ui-font-size" => {
                settings.ui_font_size = match value {
                    Value::Nil => None,
                    size => Some(font_size(size)?),
                };
                crate::theme::apply(None, cx);
            }
            // nil goes back to the theme's font.
            "font-family" => settings.font_family = font_family(value)?,
            // A multiple of the font size; nil for the default.
            "line-height" => settings.line_height = line_height(value, Settings::LINE_HEIGHT)?,
            "font-weight" => settings.font_weight = font_weight(value)?,
            "font-features" => settings.font_features = font_features(value)?,
            "ligatures" => settings.ligatures = flag(value)?,
            "font-fallbacks" => settings.font_fallbacks = font_fallbacks(value)?,
            // nil for the editor's.
            "terminal-font-family" => settings.terminal_font_family = font_family(value)?,
            "terminal-font-size" => {
                settings.terminal_font_size = match value {
                    Value::Nil => None,
                    size => Some(font_size(size)?),
                };
            }
            "terminal-line-height" => {
                settings.terminal_line_height =
                    line_height(value, Settings::TERMINAL_LINE_HEIGHT)?;
            }
            // Where a terminal opens: in a pane split off 'down or 'right
            // from the one being edited, or nil for a tab of that pane.
            "terminal-split" => settings.terminal_split = terminal_split(value)?,
            // Read when a window opens: of use in the init file.
            "lsp" => settings.lsp = flag(value)?,
            // How long a key that is a binding by itself waits to become
            // a longer one, in milliseconds; nil for as long as it takes.
            "key-timeout" => {
                settings.key_timeout = match value {
                    Value::Nil => None,
                    time => Some(milliseconds(time)?),
                };
            }
            "format-on-save" => settings.format_on_save = flag(value)?,
            // The kinds of code action made of a file before it is
            // written, before it is formatted; nil for none.
            "code-actions-on-save" => settings.code_actions_on_save = action_kinds(value)?,
            // Columns to an indent, whatever the file; nil to go by its
            // language and how it is indented already.
            "tab-width" => {
                settings.tab_width = match value {
                    Value::Nil => None,
                    width => Some(tab_width(width)?),
                };
            }
            // Each line's number its distance from the cursor's.
            "relative-number" => settings.relative_number = flag(value)?,
            "scroll-off" => settings.scroll_off = scroll_off(value)?,
            "cursor-line" => settings.cursor_line = flag(value)?,
            "color-column" => settings.color_columns = columns(value)?,
            "wrap" => settings.wrap = flag(value)?,
            "text-width" => settings.text_width = text_width(value)?,
            "inlay-hints" => settings.inlay_hints = flag(value)?,
            "code-lens" => settings.code_lens = flag(value)?,
            "semantic-tokens" => settings.semantic_tokens = flag(value)?,
            "document-colors" => settings.document_colors = flag(value)?,
            "linked-editing" => settings.linked_editing = flag(value)?,
            "format-on-type" => settings.format_on_type = flag(value)?,
            "indent-guides" => settings.indent_guides = flag(value)?,
            // Spaces marked `·`, tabs `→`, no-break spaces `␣` and
            // full-width ones `□`.
            "whitespace" => settings.whitespace = flag(value)?,
            "sticky-scroll" => settings.sticky_scroll = flag(value)?,
            // Code of other languages in a file read as code of those
            // languages: a block of Rust in a Markdown file.
            "injections" => settings.injections = flag(value)?,
            "git-gutter" => settings.git_gutter = flag(value)?,
            // A theme's name, a light one's and a dark one's, or nil.
            "theme" => {
                let choice = match value {
                    Value::Nil => crate::theme::ThemeChoice::System,
                    Value::Pair(_) => match value.to_vec()?.as_slice() {
                        [light, dark] => crate::theme::ThemeChoice::Pair(
                            light.as_str()?.to_string().into(),
                            dark.as_str()?.to_string().into(),
                        ),
                        _ => return Err(failed("theme: a name, or a light one's and a dark one's")),
                    },
                    name => crate::theme::ThemeChoice::One(name.as_str()?.to_string().into()),
                };
                crate::theme::check(&choice, cx).map_err(failed)?;
                cx.global_mut::<Settings>().theme = choice;
                crate::theme::apply(None, cx);
            }
            // Read as files are opened and saved.
            "undo-file" => settings.undo_file = flag(value)?,
            // Keep each file's unsaved changes on disk, to take up after
            // a crash; read as files change and are opened.
            "recovery" => settings.recovery = flag(value)?,
            "recovery-delay" => settings.recovery_delay = milliseconds(value)?,
            "recovery-max-size" => {
                settings.recovery_max_size = match value.as_int()? {
                    n @ 0.. => n as usize,
                    _ => return Err(failed(format!("{value} is no size, in bytes"))),
                };
            }
            // Read when a window opens, as `lsp` is.
            "project-env" => settings.project_env = flag(value)?,
            // Close brackets and quotes as they are typed.
            "auto-pairs" => {
                let on = flag(value)?;
                cx.global_mut::<VimGlobal>().0.auto_pairs = on;
            }
            // A checkout of med's `examples/`, for `med:` plugins to be
            // taken from as they are; nil to install them.
            "med-examples-dir" => {
                let dir = match value {
                    Value::Nil => None,
                    dir => Some(local_path(dir.as_str()?, cx)?),
                };
                cx.global_mut::<Settings>().examples_dir = dir;
            }
            other => {
                return Err(failed(format!(
                    "{other} is not an option \
                     (font-size ui-font-size font-family line-height font-weight font-features ligatures font-fallbacks terminal-font-family terminal-font-size terminal-line-height terminal-split lsp key-timeout auto-pairs format-on-save code-actions-on-save format-on-type tab-width relative-number scroll-off cursor-line color-column wrap text-width inlay-hints code-lens semantic-tokens document-colors linked-editing indent-guides whitespace sticky-scroll injections git-gutter undo-file recovery recovery-delay recovery-max-size theme project-env med-examples-dir)"
                )));
            }
        }
        cx.refresh_windows();
        note_owner(call, Thing::Option(option))?;
        Ok(Value::Nil)
    });

    // (set-buffer-option name value): the tab up's own value of an
    // option, over the one `set-option` gives every tab.
    interp.define_native("set-buffer-option", 2, |call, args| {
        let (option, value) = (name(&args[0])?, &args[1]);
        let set: Box<dyn FnOnce(&mut crate::editor::Editor)> = match option.as_str() {
            "tab-width" => {
                let width = tab_width(value)?;
                Box::new(move |editor| editor.options.tab_width = Some(width))
            }
            "relative-number" => {
                let on = flag(value)?;
                Box::new(move |editor| editor.options.relative_number = Some(on))
            }
            "format-on-save" => {
                let on = flag(value)?;
                Box::new(move |editor| editor.options.format_on_save = Some(on))
            }
            "code-actions-on-save" => {
                let kinds = action_kinds(value)?;
                Box::new(move |editor| editor.options.code_actions_on_save = Some(kinds))
            }
            "scroll-off" => {
                let lines = scroll_off(value)?;
                Box::new(move |editor| editor.options.scroll_off = Some(lines))
            }
            "cursor-line" => {
                let on = flag(value)?;
                Box::new(move |editor| editor.options.cursor_line = Some(on))
            }
            "color-column" => {
                let columns = columns(value)?;
                Box::new(move |editor| editor.options.color_columns = Some(columns))
            }
            "wrap" => {
                let on = flag(value)?;
                Box::new(move |editor| editor.options.wrap = Some(on))
            }
            "text-width" => {
                let cells = text_width(value)?;
                Box::new(move |editor| editor.options.text_width = Some(cells))
            }
            "inlay-hints" => {
                let on = flag(value)?;
                Box::new(move |editor| editor.options.inlay_hints = Some(on))
            }
            "code-lens" => {
                let on = flag(value)?;
                Box::new(move |editor| editor.options.code_lens = Some(on))
            }
            "document-colors" => {
                let on = flag(value)?;
                Box::new(move |editor| editor.options.document_colors = Some(on))
            }
            "linked-editing" => {
                let on = flag(value)?;
                Box::new(move |editor| editor.options.linked_editing = Some(on))
            }
            "format-on-type" => {
                let on = flag(value)?;
                Box::new(move |editor| editor.options.format_on_type = Some(on))
            }
            "semantic-tokens" => {
                let on = flag(value)?;
                Box::new(move |editor| editor.options.semantic_tokens = Some(on))
            }
            "indent-guides" => {
                let on = flag(value)?;
                Box::new(move |editor| editor.options.indent_guides = Some(on))
            }
            "whitespace" => {
                let on = flag(value)?;
                Box::new(move |editor| editor.options.whitespace = Some(on))
            }
            "sticky-scroll" => {
                let on = flag(value)?;
                Box::new(move |editor| editor.options.sticky_scroll = Some(on))
            }
            "injections" => {
                let on = flag(value)?;
                Box::new(move |editor| editor.options.injections = Some(on))
            }
            "git-gutter" => {
                let on = flag(value)?;
                Box::new(move |editor| editor.options.git_gutter = Some(on))
            }
            "ligatures" => {
                let on = flag(value)?;
                Box::new(move |editor| editor.options.ligatures = Some(on))
            }
            "auto-pairs" => {
                let on = flag(value)?;
                Box::new(move |editor| editor.vim.auto_pairs = Some(on))
            }
            other => return Err(no_buffer_option(other)),
        };
        on_buffer(app(call)?, "set-buffer-option", set)
    });

    // (reset-buffer-option name): the tab up goes by `set-option` again.
    interp.define_native("reset-buffer-option", 1, |call, args| {
        let option = name(&args[0])?;
        let reset: Box<dyn FnOnce(&mut crate::editor::Editor)> = match option.as_str() {
            "tab-width" => Box::new(|editor| editor.options.tab_width = None),
            "relative-number" => Box::new(|editor| editor.options.relative_number = None),
            "format-on-save" => Box::new(|editor| editor.options.format_on_save = None),
            "code-actions-on-save" => Box::new(|editor| editor.options.code_actions_on_save = None),
            "scroll-off" => Box::new(|editor| editor.options.scroll_off = None),
            "cursor-line" => Box::new(|editor| editor.options.cursor_line = None),
            "color-column" => Box::new(|editor| editor.options.color_columns = None),
            "wrap" => Box::new(|editor| editor.options.wrap = None),
            "text-width" => Box::new(|editor| editor.options.text_width = None),
            "inlay-hints" => Box::new(|editor| editor.options.inlay_hints = None),
            "code-lens" => Box::new(|editor| editor.options.code_lens = None),
            "document-colors" => Box::new(|editor| editor.options.document_colors = None),
            "linked-editing" => Box::new(|editor| editor.options.linked_editing = None),
            "format-on-type" => Box::new(|editor| editor.options.format_on_type = None),
            "semantic-tokens" => Box::new(|editor| editor.options.semantic_tokens = None),
            "indent-guides" => Box::new(|editor| editor.options.indent_guides = None),
            "whitespace" => Box::new(|editor| editor.options.whitespace = None),
            "sticky-scroll" => Box::new(|editor| editor.options.sticky_scroll = None),
            "injections" => Box::new(|editor| editor.options.injections = None),
            "git-gutter" => Box::new(|editor| editor.options.git_gutter = None),
            "ligatures" => Box::new(|editor| editor.options.ligatures = None),
            "auto-pairs" => Box::new(|editor| editor.vim.auto_pairs = None),
            other => return Err(no_buffer_option(other)),
        };
        on_buffer(app(call)?, "reset-buffer-option", reset)
    });

    // (buffer-language): the language of the tab up, as the status bar
    // names it ("rust", "markdown", "text" for none); nil for no tab.
    interp.define_native("buffer-language", 0, |call, _| {
        let language = active_language(app(call)?);
        Ok(language.map_or(Value::Nil, Value::from))
    });

    // (on-filetype types function): call the function, with the path,
    // each time a file of one of the types becomes the one being edited,
    // after buffer-entered. A type is an extension (any case, with or
    // without the dot) or a language as `buffer-language` names it; a
    // string, a symbol or a list of them.
    interp.define_native("on-filetype", 2, |call, args| {
        let given = match &args[0] {
            list @ Value::Pair(_) => list.to_vec()?,
            one => vec![one.clone()],
        };
        let mut types = Vec::new();
        for ty in &given {
            let ty = name(ty)
                .map_err(|_| failed(format!("on-filetype: expected a file type, got {ty}")))?;
            match ty.trim().trim_start_matches('.').to_lowercase() {
                empty if empty.is_empty() => {
                    return Err(failed("on-filetype: a file type cannot be empty"));
                }
                ty => types.push(ty),
            }
        }
        if !matches!(args[1], Value::Fn(_) | Value::Native(_)) {
            return Err(Error::new(
                ErrorKind::Type,
                format!("expected a function, got {}", args[1]),
            ));
        }
        note_owner(call, Thing::Hook("on-filetype".to_string()))?;
        let filetypes = &mut app(call)?.global_mut::<Script>().filetypes;
        filetypes.push((types, args[1].clone()));
        Ok(Value::Nil)
    });

    // (defcommand name description function): the function takes no
    // arguments. From then on the name can be bound to keys, typed on the
    // command line and given to `run`.
    interp.define_native("defcommand", 3, |call, args| {
        let (command, description) = (name(&args[0])?, args[1].as_str()?);
        if !matches!(args[2], Value::Fn(_) | Value::Native(_)) {
            return Err(Error::new(
                ErrorKind::Type,
                format!("expected a function, got {}", args[2]),
            ));
        }
        if command.is_empty() || command.ends_with('!') || command.contains(char::is_whitespace) {
            return Err(failed(format!("{command:?} is no name for a command")));
        }
        if description.is_empty() {
            return Err(failed(format!("{command} needs a description")));
        }
        let commands = app(call)?.global_mut::<Commands>();
        let built_in = med_vim::command_names().any(|name| name == command)
            || commands
                .get(&command)
                .is_some_and(|known| !matches!(known.handler, Handler::Script(_)));
        if built_in {
            return Err(failed(format!(
                "{command} is one of the editor's own commands"
            )));
        }
        // `:w` goes on meaning what it does.
        if let Some(other) = commands.resolve_ex(&command)
            && other != command
        {
            return Err(failed(format!(
                "{command} is what the command line calls {other}"
            )));
        }
        commands.register(
            command.clone(),
            description.to_string(),
            Handler::Script(args[2].clone()),
        );
        note_owner(call, Thing::Command(command.clone()))?;
        Ok(Value::from(command))
    });

    // (defoperator name description function): from then on a key bound
    // to the name is an operator, as `d` is: it waits for a motion or a
    // text object, or acts on what is selected, and typed twice it takes
    // the line. The function is called with where the text starts and
    // where it ends, each as (line column), and 'chars or 'lines. It
    // changes the text itself: the operator changes nothing.
    interp.define_native("defoperator", 3, |call, args| {
        let (command, description) = (name(&args[0])?, args[1].as_str()?);
        if !matches!(args[2], Value::Fn(_) | Value::Native(_)) {
            return Err(Error::new(
                ErrorKind::Type,
                format!("expected a function, got {}", args[2]),
            ));
        }
        if command.is_empty() || command.ends_with('!') || command.contains(char::is_whitespace) {
            return Err(failed(format!("{command:?} is no name for an operator")));
        }
        if description.is_empty() {
            return Err(failed(format!("{command} needs a description")));
        }
        let commands = app(call)?.global_mut::<Commands>();
        let taken = med_vim::command_names().any(|name| name == command)
            || commands
                .get(&command)
                .is_some_and(|known| !matches!(known.handler, Handler::Operator(_)));
        if taken {
            return Err(failed(format!("{command} is a command already")));
        }
        if let Some(other) = commands.resolve_ex(&command)
            && other != command
        {
            return Err(failed(format!(
                "{command} is what the command line calls {other}"
            )));
        }
        commands.register(
            command.clone(),
            description.to_string(),
            Handler::Operator(args[2].clone()),
        );
        let shared = &mut app(call)?.global_mut::<VimGlobal>().0;
        shared.define_operator(&command);
        note_owner(call, Thing::Command(command.clone()))?;
        Ok(Value::from(command))
    });

    // (run command [argument [count]]): the command by any name the
    // command line knows it by, a `!` included, as if `count` had been
    // typed before its key. It has run when this returns.
    interp.define_native("run", Arity::between(1, 3), |call, args| {
        let line = args[0].as_str()?;
        let (given, bang) = match line.strip_suffix('!') {
            Some(given) => (given, true),
            None => (line, false),
        };
        let count = match args.get(2) {
            None | Some(Value::Nil) => None,
            Some(count) => match count.as_int()? {
                count @ 1.. => Some(count as usize),
                _ => return Err(failed(format!("{count} is no count"))),
            },
        };
        let invocation = Args {
            count,
            arg: match args.get(1) {
                None | Some(Value::Nil) => String::new(),
                Some(arg) => arg.display(),
            },
            bang,
            range: None,
        };
        let cx = app(call)?;
        let commands = cx.global::<Commands>();
        let Some(command) = commands.resolve_ex(given) else {
            return Err(failed(format!("there is no command {given}")));
        };
        // Another command of the user's: the interpreter is right here.
        match commands.handler(&command) {
            Some(Handler::Script(function)) => {
                invoke(call.interp, call.host, &function, &[], &invocation)?;
                return Ok(Value::Nil);
            }
            Some(Handler::Operator(_)) => {
                return Err(failed(format!(
                    "{command} is an operator: it runs from a key"
                )));
            }
            _ => {}
        }
        if origin(cx).is_none() {
            return Err(failed(format!("there is no window to run {command} in")));
        }
        let ran = in_workspace(cx, |workspace, window, cx| {
            workspace.run_command(&command, &invocation, window, cx);
        });
        match ran {
            Some(()) => Ok(Value::Nil),
            None => Err(failed(format!("the window to run {command} in is gone"))),
        }
    });

    // (current-file): the path of the file being edited, or nil.
    interp.define_native("current-file", 0, |call, _| {
        let cx = app(call)?;
        let path = origin(cx).and_then(|origin| {
            let read = |workspace: &Workspace, cx: &App| {
                let editor = workspace.active_editor()?;
                editor.read(cx).path.clone()
            };
            origin.workspace.read_with(cx, read).ok().flatten()
        });
        Ok(path.map_or(Value::Nil, |path| Value::from(path.display().to_string())))
    });

    // (project-root): the directory the window was opened on, or nil.
    interp.define_native("project-root", 0, |call, _| {
        let root = project_root(app(call)?);
        Ok(root.map_or(Value::Nil, |root| Value::from(root.display().to_string())))
    });

    // (save-files): write every file of the window with unsaved changes,
    // as the text is: not formatted, as `:w` would, and not over a file
    // changed on disk since it was read, nor in the middle of an insert.
    // Says nothing. The paths of the files written.
    interp.define_native("save-files", 0, |call, _| {
        let cx = app(call)?;
        let written = in_workspace(cx, |workspace, window, cx| workspace.save_files(window, cx));
        let written = written.unwrap_or_default().into_iter();
        Ok(Value::list(
            written.map(|path| Value::from(path.display().to_string())),
        ))
    });

    // (recovery-files): the files of the project with unsaved changes that
    // a med which stopped left, as (:path :time :stale): the path from the
    // root, when they were kept in seconds since 1970, and whether the file
    // changed since, so that `:recover` alone takes them.
    interp.define_native("recovery-files", 0, |call, _| {
        let cx = app(call)?;
        let Some(origin) = origin(cx) else {
            return Ok(Value::Nil);
        };
        let me = origin.workspace.entity_id();
        let read = |workspace: &Workspace, cx: &App| {
            let root = workspace.root().to_path_buf();
            let left = workspace.left_unsaved(me, cx).into_iter().map(|left| {
                let path = left.path.strip_prefix(&root).unwrap_or(&left.path);
                crate::host::record([
                    ("path", Value::from(path.display().to_string())),
                    ("time", Value::Int(left.written as i64)),
                    ("stale", Value::Bool(left.stale)),
                ])
            });
            Value::list(left)
        };
        Ok(origin.workspace.read_with(cx, read).unwrap_or(Value::Nil))
    });

    // (recent-projects): the directories windows were opened on, the last
    // first, as long as they are still there.
    interp.define_native("recent-projects", 0, |call, _| {
        let cx = app(call)?;
        let file = cx.global::<Settings>().projects_file.clone();
        let projects = file.map(|file| crate::projects::read(&file));
        let projects = projects.unwrap_or_default().into_iter();
        let projects = projects.filter(|project| project.is_dir());
        Ok(Value::list(
            projects.map(|project| Value::from(project.display().to_string())),
        ))
    });

    // (open-project dir): bring up the window on the directory, a new one
    // if none is open on it yet.
    interp.define_native("open-project", 1, |call, args| {
        let path = Path::new(args[0].as_str()?);
        let dir = match path.canonicalize() {
            Ok(dir) if dir.is_dir() => dir,
            _ => {
                let problem = format!("open-project: {} is no directory", path.display());
                return Err(failed(problem));
            }
        };
        crate::open_project(dir, app(call)?);
        Ok(Value::Nil)
    });

    // (open-file path [line [column]]): open the file in a tab, or go to
    // the tab that has it, and to the line and column, counted from 1.
    // Whether there was a file to open.
    interp.define_native("open-file", Arity::between(1, 3), |call, args| {
        let path = PathBuf::from(args[0].as_str()?);
        let place = |index: usize| match args.get(index) {
            None | Some(Value::Nil) => Ok(None),
            Some(Value::Int(place)) if *place >= 1 => Ok(Some(*place as usize - 1)),
            Some(other) => Err(failed(format!(
                "open-file: expected a line or column from 1, got {other}"
            ))),
        };
        let position = place(1)?.map(|line| Ok::<_, Error>((line, place(2)?.unwrap_or(0))));
        let position = position.transpose()?;
        let cx = app(call)?;
        let opened = in_workspace(cx, |workspace, window, cx| {
            workspace.open_at(&path, position, window, cx)
        });
        match opened {
            Some(opened) => Ok(Value::Bool(opened)),
            None => Err(failed("there is no window to open a file in")),
        }
    });

    // (set-locations places [:title text] [:replace true]): keep the
    // places as the list `locations.next` goes through, the cursor where
    // it is. A place has at least :path, the project's if it is not
    // absolute, and :line, from 1; :col is 1 without one, and :text the
    // line's own; what else it has it keeps. With :replace, the list in
    // use gives way if it has the same title. How many places there are.
    interp.define_native("set-locations", Arity::at_least(1), |call, args| {
        let (mut title, mut replace) = ("places".to_string(), false);
        for option in args[1..].chunks(2) {
            match option {
                [Value::Keyword(key), value] if &*key.name() == "title" => {
                    title = value.as_str()?.to_string()
                }
                [Value::Keyword(key), value] if &*key.name() == "replace" => {
                    replace = value.is_truthy()
                }
                [other, ..] => {
                    return Err(failed(format!(
                        "set-locations: expected :title or :replace with a value, got {other}"
                    )));
                }
                [] => unreachable!("chunks are not empty"),
            }
        }
        let cx = app(call)?;
        let Some(root) = project_root(cx) else {
            return Err(failed(
                "set-locations: there is no window to keep places for",
            ));
        };
        let from_one = |name: &str, value: &Value| match value {
            Value::Int(count) if *count >= 1 => Ok(*count as usize - 1),
            other => Err(failed(format!(
                "set-locations: expected a {name} from 1, got {other}"
            ))),
        };
        // A line is as its tab has it, or else as it is on disk.
        let open = in_workspace(cx, |workspace, _, cx| workspace.open_texts(cx));
        let mut files: HashMap<PathBuf, Option<String>> = (open.unwrap_or_default().into_iter())
            .map(|(path, text)| (path, Some(text)))
            .collect();
        let mut places = Vec::new();
        for given in args[0].to_vec()? {
            let (mut path, mut line, mut col, mut text) = (None, None, 0, None);
            let mut extra = Vec::new();
            for field in given.to_vec()?.chunks(2) {
                let [Value::Keyword(key), value] = field else {
                    return Err(failed(format!(
                        "set-locations: expected a place as (:path ... :line ...), got {given}"
                    )));
                };
                match (&*key.name(), value) {
                    ("path", value) => path = Some(PathBuf::from(value.as_str()?)),
                    ("line", value) => line = Some(from_one("line", value)?),
                    ("col", Value::Nil) | ("text", Value::Nil) => {}
                    ("col", value) => col = from_one("column", value)?,
                    ("text", value) => text = Some(value.as_str()?.to_string()),
                    // Said anew of each place as it is read back.
                    ("file" | "index", _) => {}
                    (name, value) => extra.push((name.to_string(), value.clone())),
                }
            }
            let (Some(path), Some(line)) = (path, line) else {
                return Err(failed(format!(
                    "set-locations: a place needs a :path and a :line, got {given}"
                )));
            };
            let path = if path.is_absolute() {
                path
            } else {
                root.join(path)
            };
            let text = text.unwrap_or_else(|| {
                let file = (files.entry(path.clone()))
                    .or_insert_with(|| std::fs::read_to_string(&path).ok());
                let said = file.as_deref().and_then(|text| text.lines().nth(line));
                said.unwrap_or_default().trim().to_string()
            });
            places.push(crate::places::PlaceItem {
                path,
                line,
                col,
                utf16: false,
                text,
                extra,
            });
        }
        let kept = in_workspace(cx, |workspace, window, cx| {
            workspace.keep_places(&title, places, replace, window, cx)
        });
        match kept {
            Some(count) => Ok(Value::Int(count as i64)),
            None => Err(failed(
                "set-locations: there is no window to keep places for",
            )),
        }
    });

    // (locations): the list of places being gone through, as (:title
    // :index :count :list :lists :places): which place was gone to last,
    // from 0, or nil; which list of how many it is, from 1; and the
    // places, each as `grep` gives them, where they are now, with its
    // :index. nil if there is no list.
    interp.define_native("locations", 0, |call, _| {
        let cx = app(call)?;
        let list = in_workspace(cx, |workspace, _, cx| workspace.places_value(cx));
        list.ok_or_else(|| failed("locations: there is no window"))
    });

    // (location-go n): go to the place n of the list, from 0, as
    // `locations.go` does. Whether there is such a place.
    interp.define_native("location-go", 1, |call, args| {
        let index = match &args[0] {
            Value::Int(index) if *index >= 0 => *index as usize,
            other => {
                return Err(failed(format!(
                    "location-go: expected which place, from 0, got {other}"
                )));
            }
        };
        let cx = app(call)?;
        let went = in_workspace(cx, |workspace, window, cx| {
            workspace.go_to_place(index, window, cx)
        });
        match went {
            Some(went) => Ok(Value::Bool(went)),
            None => Err(failed(
                "location-go: there is no window to go to a place in",
            )),
        }
    });

    // (open-with extensions function): files with one of the extensions
    // (a string or a list of them, any case, with or without the dot) are
    // opened by calling the function with the file's absolute path, in
    // place of an editor. nil for the function puts editors back.
    interp.define_native("open-with", 2, |call, args| {
        let given = match &args[0] {
            Value::Str(_) => vec![args[0].clone()],
            list @ Value::Pair(_) => list.to_vec()?,
            other => {
                return Err(failed(format!(
                    "open-with: expected extensions, got {other}"
                )));
            }
        };
        let mut extensions = Vec::new();
        for extension in &given {
            let Value::Str(text) = extension else {
                return Err(failed(format!(
                    "open-with: expected an extension, got {extension}"
                )));
            };
            match text.trim().trim_start_matches('.').to_lowercase() {
                empty if empty.is_empty() => {
                    return Err(failed("open-with: an extension cannot be empty"));
                }
                extension => extensions.push(extension),
            }
        }
        let function = match &args[1] {
            Value::Nil => None,
            function @ (Value::Fn(_) | Value::Native(_)) => Some(function.clone()),
            other => {
                return Err(failed(format!(
                    "open-with: expected a function or nil, got {other}"
                )));
            }
        };
        for extension in &extensions {
            note_owner(call, Thing::Opener(extension.clone()))?;
        }
        let openers = &mut app(call)?.global_mut::<Script>().openers;
        for extension in extensions {
            match &function {
                Some(function) => openers.insert(extension, function.clone()),
                None => openers.remove(&extension),
            };
        }
        Ok(Value::Nil)
    });

    // (open-as-text path): open the file in an editor even if `open-with`
    // has a function for it, as for an SVG to change. True if it was.
    interp.define_native("open-as-text", 1, |call, args| {
        let path = PathBuf::from(args[0].as_str()?);
        let opened = in_workspace(app(call)?, |workspace, window, cx| {
            workspace.open_as_text(&path, window, cx)
        });
        match opened {
            Some(opened) => Ok(Value::Bool(opened)),
            None => Err(failed("there is no window to open a file in")),
        }
    });

    // (open-scratch name [text [on-save]]): go to the tab of text called
    // `name`, which is no file, or make one. Given text, that is what the
    // tab has, as written; given a function, `:w` calls it with the text,
    // as a command, and until then the text is unsaved. Without one there is nothing to
    // lose, and nowhere to write it.
    interp.define_native("open-scratch", Arity::between(1, 3), |call, args| {
        let name = match args[0].as_str()? {
            "" => return Err(failed("open-scratch: a tab needs a name")),
            name => name.to_string(),
        };
        let text = match args.get(1) {
            None | Some(Value::Nil) => None,
            Some(text) => Some(text.as_str()?.to_string()),
        };
        let on_save = match args.get(2) {
            None | Some(Value::Nil) => None,
            Some(function @ (Value::Fn(_) | Value::Native(_))) => Some(function.clone()),
            Some(other) => {
                return Err(Error::new(
                    ErrorKind::Type,
                    format!("open-scratch: expected a function to write with, got {other}"),
                ));
            }
        };
        let cx = app(call)?;
        let opened = in_workspace(cx, |workspace, window, cx| {
            workspace.open_scratch(&name, text.as_deref(), on_save, window, cx)
        });
        match opened {
            Some(()) => Ok(Value::from(name)),
            None => Err(failed("there is no window to open a tab in")),
        }
    });

    // (rename-scratch name): call the tab of text being edited, which
    // `open-scratch` made, `name` instead, where it is, with its text and
    // what `:w` calls. An error when another such tab has the name.
    interp.define_native("rename-scratch", 1, |call, args| {
        let name = match args[0].as_str()? {
            "" => return Err(failed("rename-scratch: a tab needs a name")),
            name => name.to_string(),
        };
        let cx = app(call)?;
        let renamed = in_workspace(cx, |workspace, window, cx| {
            workspace.rename_scratch(&name, window, cx)
        });
        match renamed {
            Some(Ok(())) => Ok(Value::from(name)),
            Some(Err(problem)) => Err(failed(problem)),
            None => Err(failed("there is no window to rename a tab in")),
        }
    });

    // (scratch-name): the name of the tab of text being edited, if it is
    // one of `open-scratch`'s, or nil.
    interp.define_native("scratch-name", 0, |call, _| {
        let cx = app(call)?;
        let name = origin(cx).and_then(|origin| {
            let read = |workspace: &Workspace, cx: &App| {
                let editor = workspace.active_editor()?.read(cx);
                Some(editor.scratch.as_ref()?.name.clone())
            };
            origin.workspace.read_with(cx, read).ok().flatten()
        });
        Ok(name.map_or(Value::Nil, |name| Value::from(name.as_ref())))
    });

    // (panes): the panes, from the top left, each as what it shows:
    // (:focused :scratch :path :terminal :panel), the focused one's
    // :focused true, the others' false; :scratch the name of its tab if
    // `open-scratch` made it, :path its file, :terminal the number of its
    // terminal, :panel the number of its panel's tab, or nil.
    interp.define_native("panes", 0, |call, _| {
        let cx = app(call)?;
        let infos = origin(cx).and_then(|origin| {
            let read = |workspace: &Workspace, cx: &App| workspace.pane_infos(cx);
            origin.workspace.read_with(cx, read).ok()
        });
        let text = |text: Option<String>| text.map_or(Value::Nil, Value::from);
        Ok(Value::list(infos.unwrap_or_default().into_iter().map(
            |info| {
                crate::host::record([
                    ("focused", Value::Bool(info.focused)),
                    ("scratch", text(info.scratch.map(|name| name.to_string()))),
                    (
                        "path",
                        text(info.path.map(|path| path.display().to_string())),
                    ),
                    (
                        "terminal",
                        info.terminal
                            .map_or(Value::Nil, |id| Value::from(id as i64)),
                    ),
                    (
                        "panel",
                        info.panel.map_or(Value::Nil, |id| Value::from(id as i64)),
                    ),
                ])
            },
        )))
    });

    // (tabs): every tab of the window, in every pane from the top left,
    // shown or not: (:pane :tab :shown :focused :path :file :scratch
    // :terminal :panel :title :modified :used). `:pane` is which pane it
    // is in, as `with-pane` counts them, and `:tab` which tab of that
    // pane, both from 0. `:shown` is whether its pane shows it, and
    // `:focused` whether it is the tab being edited. `:path`, `:scratch`,
    // `:terminal` and `:panel` are as `panes` has them, `:file` the path
    // from the project's root, `:title` what the tab is called. `:used`
    // is how many tabs had the keys since it last had them: 0 for the
    // tab being edited, 1 for the one before it.
    interp.define_native("tabs", 0, |call, _| {
        let cx = app(call)?;
        let infos = origin(cx).and_then(|origin| {
            let read = |workspace: &Workspace, cx: &App| workspace.tab_infos(cx);
            origin.workspace.read_with(cx, read).ok()
        });
        let text = |text: Option<String>| text.map_or(Value::Nil, Value::from);
        let number = |number: Option<u64>| number.map_or(Value::Nil, |id| Value::from(id as i64));
        Ok(Value::list(infos.unwrap_or_default().into_iter().map(
            |info| {
                crate::host::record([
                    ("pane", Value::from(info.pane as i64)),
                    ("tab", Value::from(info.tab as i64)),
                    ("shown", Value::Bool(info.shown)),
                    ("focused", Value::Bool(info.focused)),
                    (
                        "path",
                        text(info.path.map(|path| path.display().to_string())),
                    ),
                    ("file", text(info.file)),
                    ("scratch", text(info.scratch.map(|name| name.to_string()))),
                    ("terminal", number(info.terminal)),
                    ("panel", number(info.panel)),
                    ("title", Value::from(info.title)),
                    ("modified", Value::Bool(info.modified)),
                    ("used", Value::from(info.used as i64)),
                ])
            },
        )))
    });

    // (show-tab pane tab): show that tab of that pane, as `tabs` numbers
    // them, and give it the keys. False if there is no such tab.
    interp.define_native("show-tab", 2, |call, args| {
        let (pane, tab) = (args[0].as_int()?, args[1].as_int()?);
        let (Ok(pane), Ok(tab)) = (usize::try_from(pane), usize::try_from(tab)) else {
            return Ok(Value::Bool(false));
        };
        let cx = app(call)?;
        let shown = in_workspace(cx, |workspace, window, cx| {
            workspace.show_tab(pane, tab, window, cx)
        });
        Ok(Value::Bool(shown.unwrap_or(false)))
    });

    // (scratch-tabs): every tab of text `open-scratch` made, in every
    // pane from the top left, shown or not: (:name :modified :text).
    interp.define_native("scratch-tabs", 0, |call, _| {
        let cx = app(call)?;
        let tabs = origin(cx).and_then(|origin| {
            let read = |workspace: &Workspace, cx: &App| workspace.scratch_tabs(cx);
            origin.workspace.read_with(cx, read).ok()
        });
        Ok(Value::list(tabs.unwrap_or_default().into_iter().map(
            |(name, modified, text)| {
                crate::host::record([
                    ("name", Value::from(name.as_ref())),
                    ("modified", Value::Bool(modified)),
                    ("text", Value::from(text)),
                ])
            },
        )))
    });

    // (with-pane n function): call the function with the nth pane of
    // `panes`, from 0, as the one being edited, then go back to the one
    // that was, which keeps the keyboard. What the function does to the
    // tab being edited is done in that pane.
    interp.define_native("with-pane", 2, |call, args| {
        let nth = args[0].as_int()?;
        let function = args[1].clone();
        let entered = usize::try_from(nth).ok().and_then(|nth| {
            let cx = app(call).ok()?;
            in_workspace(cx, |workspace, window, cx| {
                workspace.enter_pane(nth, window, cx)
            })
            .flatten()
        });
        let Some(left) = entered else {
            return Err(failed(format!("with-pane: there is no pane {nth}")));
        };
        let result = call.apply(&function, &[]);
        let cx = app(call)?;
        in_workspace(cx, |workspace, window, cx| {
            workspace.leave_pane(left, window, cx)
        });
        result
    });

    // (modified?): whether the tab up has changes that are not written.
    interp.define_native("modified?", 0, |call, _| {
        let cx = app(call)?;
        let dirty = origin(cx).and_then(|origin| {
            let read = |workspace: &Workspace, cx: &App| {
                Some(workspace.active_editor()?.read(cx).is_dirty())
            };
            origin.workspace.read_with(cx, read).ok().flatten()
        });
        Ok(Value::Bool(dirty.unwrap_or(false)))
    });

    // (focus-editor): give the keyboard back to the file being edited.
    interp.define_native("focus-editor", 0, |call, _| {
        let cx = app(call)?;
        match in_workspace(cx, |workspace, window, cx| {
            workspace.focus_editor(window, cx)
        }) {
            Some(()) => Ok(Value::Nil),
            None => Err(failed("there is no window with an editor")),
        }
    });

    // (open-terminal [command [dir]] [:split 'down|'right|nil]): a
    // terminal, with the keys, running `command` rather than the shell, in
    // `dir` (the project's root for nil, or what a relative path is from)
    // and the project's environment: in a pane split off from the one
    // being edited, or a tab of it for a :split of nil, where the option
    // terminal-split says without one. With neither, the terminal still
    // running, if there is one. Its number, for the other terminal
    // functions.
    interp.define_native("open-terminal", Arity::at_least(0), |call, args| {
        let at = args
            .iter()
            .position(|arg| matches!(arg, Value::Keyword(_)))
            .unwrap_or(args.len());
        let (given, options) = args.split_at(at);
        if given.len() > 2 {
            return Err(failed(
                "open-terminal: a command and a directory, then :split, at most",
            ));
        }
        let mut split = None;
        for option in options.chunks(2) {
            match option {
                [Value::Keyword(key), value] if &*key.name() == "split" => {
                    split = Some(terminal_split(value)?);
                }
                _ => {
                    return Err(failed(format!(
                        "open-terminal: expected :split and where, got {}",
                        option[0]
                    )));
                }
            }
        }
        let text = |index: usize| match given.get(index) {
            None | Some(Value::Nil) => Ok(None),
            Some(text) => text.as_str().map(|text| Some(text.to_string())),
        };
        let command = text(0)?.filter(|command| !command.trim().is_empty());
        let dir = text(1)?;
        let cx = app(call)?;
        let split = split.unwrap_or(cx.global::<Settings>().terminal_split);
        let opened = in_workspace(cx, |workspace, window, cx| {
            let cwd = match &dir {
                Some(dir) => workspace.root().join(dir),
                None => workspace.root().to_path_buf(),
            };
            let new = dir.is_some();
            let view = workspace.open_terminal(command, cwd, new, split, window, cx)?;
            Some(crate::workspace::terminal_id(&view))
        });
        match opened {
            Some(Some(id)) => Ok(Value::from(id as i64)),
            Some(None) => Err(failed("open-terminal: the terminal could not be started")),
            None => Err(failed("there is no window to open a terminal in")),
        }
    });

    // (terminals): every terminal, from the top left pane, as
    // (:id :title :command :running :exit): :command what it was started
    // to run, nil for the shell; :exit its exit code once it is done, nil
    // until then or if it was killed.
    interp.define_native("terminals", 0, |call, _| {
        let cx = app(call)?;
        let infos = origin(cx).and_then(|origin| {
            let read = |workspace: &Workspace, cx: &App| workspace.terminal_infos(cx);
            origin.workspace.read_with(cx, read).ok()
        });
        Ok(Value::list(infos.unwrap_or_default().into_iter().map(
            |info| {
                crate::host::record([
                    ("id", Value::from(info.id as i64)),
                    ("title", Value::from(info.title)),
                    ("command", info.command.map_or(Value::Nil, Value::from)),
                    ("running", Value::Bool(info.running)),
                    (
                        "exit",
                        info.exit_code
                            .map_or(Value::Nil, |code| Value::from(code as i64)),
                    ),
                ])
            },
        )))
    });

    // (terminal-send id text): `text` to the program in terminal `id`, as
    // if typed: "\r" is enter. False if the program is done.
    interp.define_native("terminal-send", 2, |call, args| {
        let text = args[1].as_str()?.to_string();
        let view = terminal_arg(call, &args[0], "terminal-send")?;
        let cx = app(call)?;
        let sent = view.update(cx, |view, _| view.send(&text));
        Ok(Value::Bool(sent))
    });

    // (terminal-keys id keys): keys to the program in terminal `id`, as
    // `bind` writes them, "<C-c>" or "q<CR>", as if pressed. False if the
    // program is done.
    interp.define_native("terminal-keys", 2, |call, args| {
        let keys = med_vim::parse_keys(args[1].as_str()?);
        let view = terminal_arg(call, &args[0], "terminal-keys")?;
        let cx = app(call)?;
        let sent = view.update(cx, |view, _| view.send_keys(&keys));
        Ok(Value::Bool(sent))
    });

    // (terminal-text id): what went by in terminal `id`, and its screen,
    // as text, a line for each row.
    interp.define_native("terminal-text", 1, |call, args| {
        let view = terminal_arg(call, &args[0], "terminal-text")?;
        let cx = app(call)?;
        Ok(Value::from(view.read(cx).history().text))
    });

    // (close-terminal id): close the tab of terminal `id`, hanging up on
    // its program. False if there is no such terminal.
    interp.define_native("close-terminal", 1, |call, args| {
        let id = args[0].as_int()?;
        let cx = app(call)?;
        let closed = in_workspace(cx, |workspace, window, cx| {
            u64::try_from(id).is_ok_and(|id| workspace.close_terminal(id, window, cx))
        });
        Ok(Value::Bool(closed.unwrap_or(false)))
    });

    // (load path) or (load path :fetch): run another file. A path that
    // does not start at the top is looked for beside the file that asks,
    // or else in the configuration directory. `gh:owner/repo/path@ref` is
    // a file on GitHub, downloaded the first time and kept (github.rs);
    // beside it are the other files of that repository, at that ref.
    // With :fetch, what this loads from GitHub is downloaded again. It
    // gives the file's name, or nil when something went wrong in it: that
    // is said, and does not stop the program that loads it.
    interp.define_native("load", Arity::between(1, 2), |call, args| {
        let given = args[0].as_str()?;
        let fetch = match args.get(1) {
            None => false,
            Some(value) if name(value)? == "fetch" => true,
            Some(value) => return Err(failed(format!("load: {value} is not :fetch"))),
        };
        let cx = app(call)?;
        let fetch = fetch
            || cx
                .global::<Script>()
                .loading
                .iter()
                .any(|loading| loading.fetch);
        let from = place(given, cx)?;
        let path = match &from {
            Place::File(path) => path.clone(),
            Place::GitHub(file) => {
                let Some(dir) = cx.global::<Settings>().github_dir.clone() else {
                    return Err(failed(format!("{file}: there is nowhere to keep it")));
                };
                let path = file.cache_path(&dir);
                if fetch || !path.is_file() {
                    file.fetch(&path).map_err(failed)?;
                }
                path
            }
        };
        let source =
            std::fs::read_to_string(&path).map_err(|error| failed(format!("{from}: {error}")))?;
        let name = from.to_string();
        // The same file however the path to it was written: it may declare
        // its module again.
        let origin = match &from {
            Place::File(_) => std::fs::canonicalize(&path)
                .map_or_else(|_| name.clone(), |path| path.display().to_string()),
            Place::GitHub(_) => name.clone(),
        };
        match run_loaded(call, Loading { from, fetch }, &source, &origin, false)? {
            Ok(_) => Ok(Value::from(name)),
            // What goes wrong in the file stays there: the program that
            // loads it goes on, and so do the other files it loads. What
            // the file did before that stays done.
            Err(error) => {
                tell(app(call)?, in_file(&name, &error));
                Ok(Value::Nil)
            }
        }
    });

    // (add-hook name function): call the function when what the hook is
    // named after happens. See HOOKS.
    interp.define_native("add-hook", 2, |call, args| {
        let given = name(&args[0])?;
        let Some(hook) = HOOKS.iter().find(|hook| **hook == given) else {
            return Err(failed(format!(
                "{given} is not a hook ({})",
                HOOKS.join(" ")
            )));
        };
        if !matches!(args[1], Value::Fn(_) | Value::Native(_)) {
            return Err(Error::new(
                ErrorKind::Type,
                format!("expected a function, got {}", args[1]),
            ));
        }
        note_owner(call, Thing::Hook(hook.to_string()))?;
        let hooks = &mut app(call)?.global_mut::<Script>().hooks;
        hooks.entry(hook).or_default().push(args[1].clone());
        Ok(Value::Nil)
    });

    // (theme-color name): a color of the theme in use, as "#rrggbb", or
    // "#rrggbbaa" where it can be seen through. A layout can ask too.
    interp.define_native("theme-color", 1, |call, args| {
        let (_, named) = crate::panel::theme_color("theme-color", &args[0])?;
        Ok(Value::from(crate::theme::hex(
            named.of(call.host::<App>()?),
        )))
    });

    // (highlight text language): the colors the theme gives the text's
    // syntax, for each of its lines a list of (start end color) as `text`
    // takes them in `:spans`, in chars of the line. The language is a name
    // as `buffer-language` gives it, or a file's path to tell it by; nil if
    // med has no grammar for it.
    interp.define_native("highlight", 2, |call, args| {
        let text = args[0].as_str()?;
        let name = args[1].as_str()?;
        let lang = crate::syntax::lang_named(name)
            .or_else(|| crate::syntax::lang_for_path(Path::new(name)));
        let buf = med_core::Buffer::new(text);
        let Some(syntax) = lang.and_then(|lang| crate::syntax::Syntax::new(lang, &buf)) else {
            return Ok(Value::Nil);
        };
        let cx = call.host::<App>()?;
        let theme = gpui::component::ActiveTheme::theme(&*cx)
            .highlight_theme
            .clone();
        let colors: Vec<Option<String>> = syntax
            .capture_names()
            .iter()
            .map(|name| {
                let style = theme.style(name)?;
                style.color.map(crate::theme::hex)
            })
            .collect();
        // Each char's color: a capture inside another is over it.
        let mut painted: Vec<Option<usize>> = vec![None; buf.len_chars()];
        for capture in syntax.captures(&buf, 0..buf.len_bytes()) {
            let index = capture.index as usize;
            if colors[index].is_none() {
                continue;
            }
            let from = buf.byte_to_char(capture.range.start);
            let to = buf.byte_to_char(capture.range.end).min(painted.len());
            for char in &mut painted[from..to] {
                *char = Some(index);
            }
        }
        let mut lines = Vec::new();
        let mut at = 0;
        for line in text.split('\n') {
            let count = line.chars().count();
            let mut spans = Vec::new();
            let mut start = 0;
            while start < count {
                let color = painted.get(at + start).copied().flatten();
                let mut end = start + 1;
                while end < count && painted.get(at + end).copied().flatten() == color {
                    end += 1;
                }
                if let Some(index) = color {
                    let hex = colors[index].clone().unwrap_or_default();
                    spans.push(Value::list([
                        Value::Int(start as i64),
                        Value::Int(end as i64),
                        Value::from(hex),
                    ]));
                }
                start = end;
            }
            lines.push(Value::list(spans));
            at += count + 1;
        }
        Ok(Value::list(lines))
    });

    // (diff-words old new): what of a line was changed into another: the
    // chars of each that are not in the other, (olds news), each a list of
    // (start end).
    interp.define_native("diff-words", 2, |_, args| {
        let (old, new) = med_git::word_changes(args[0].as_str()?, args[1].as_str()?);
        let ranges = |ranges: Vec<std::ops::Range<usize>>| {
            Value::list(ranges.into_iter().map(|range| {
                Value::list([Value::Int(range.start as i64), Value::Int(range.end as i64)])
            }))
        };
        Ok(Value::list([ranges(old), ranges(new)]))
    });

    // (conflicts text [ours theirs]): the blocks of conflicting lines git
    // left in a text, each (:start :base :middle :end :ours-label
    // :theirs-label :ours :theirs): the lines of its markers, from 1 (base
    // nil without a `|||||||`), what git wrote after `<<<<<<<` and
    // `>>>>>>>`, and given each side's file, where the block's side is in
    // it, (start end) from 1, the end past the last line.
    interp.define_native("conflicts", Arity::between(1, 3), |_, args| {
        let text = args[0].as_str()?;
        let found = match args {
            [_, ours, theirs] => med_git::conflict_places(text, ours.as_str()?, theirs.as_str()?),
            [_] => med_git::conflicts(text),
            _ => return Err(failed("conflicts: a text, or a text and both sides' files")),
        };
        let line = |n: usize| Value::Int(n as i64 + 1);
        let range = |range: &Option<std::ops::Range<usize>>| match range {
            Some(range) => Value::list([line(range.start), line(range.end)]),
            None => Value::Nil,
        };
        Ok(Value::list(found.iter().map(|block| {
            crate::host::record([
                ("start", line(block.start)),
                ("base", block.base.map_or(Value::Nil, line)),
                ("middle", line(block.middle)),
                ("end", line(block.end)),
                ("ours-label", Value::from(block.ours_label.as_str())),
                ("theirs-label", Value::from(block.theirs_label.as_str())),
                ("ours", range(&block.ours)),
                ("theirs", range(&block.theirs)),
            ])
        })))
    });

    // (conflict-lines text ours theirs): for each line of a text with
    // conflicts, the line of each side's file to show beside it, from 1:
    // (ours theirs), each a list as long as the text has lines.
    interp.define_native("conflict-lines", 3, |_, args| {
        let [ours, theirs] =
            med_git::conflict_lines(args[0].as_str()?, args[1].as_str()?, args[2].as_str()?);
        let side =
            |lines: Vec<usize>| Value::list(lines.into_iter().map(|n| Value::Int(n as i64 + 1)));
        Ok(Value::list([side(ours), side(theirs)]))
    });

    // (set-theme-color name color): put a color, "#rrggbb" or another of
    // the theme's, in place of the theme's, over whichever theme is put
    // on; nil for the theme's own again.
    interp.define_native("set-theme-color", 2, |call, args| {
        let key = "set-theme-color";
        let (name, named) = crate::panel::theme_color(key, &args[0])?;
        let color = match &args[1] {
            Value::Nil => None,
            color => Some(crate::panel::color(key, color)?),
        };
        crate::theme::set_color(name, named, color, app(call)?);
        Ok(Value::Nil)
    });

    // (message part...): say something in the status bar.
    interp.define_native("message", Arity::at_least(1), |call, args| {
        let text: String = args.iter().map(Value::display).collect();
        app(call)?
            .global_mut::<Script>()
            .messages
            .push(text.clone());
        Ok(Value::from(text))
    });
}
