//! The window's root view: tabs of editors, the status bar, the panels
//! programs define, and the ex commands that act on them.

use crate::cli::Asked;
use crate::commands::{Args, Commands, Handler, RunCommand};
use crate::defaults::{self, InstallError, Source};
use crate::editor::{Editor, EditorEvent, Scratch};
use crate::env::{self, EnvCell, ProjectEnv};
use crate::lsp::{LspEvent, LspStore, uri_to_path};
use crate::pane::{Axis, Direction, Layout, PaneId};
use crate::places::{PlaceItem, PlaceList, Places, Step};
use crate::session::{self, Saved, SavedPane, SavedTab, Session};
use crate::terminal::{TermView, TermViewEvent};
use crate::user_panel::{At, PanelView, UserPanel, UserPanels};
use crate::{help, script};
use gpui::component::{ActiveTheme as _, TitleBar};
use gpui::prelude::*;
use gpui::*;
use lsp_types as lsp;
use med_lisp::Value;
use med_vim::Mode;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// How many of the `:` line's matches show at a time.
const CMDLINE_MENU_ROWS: usize = 10;

/// Said when a place of a list is asked for, and there was never a list.
const NO_PLACES: &str = "There is no list of places";

pub struct Workspace {
    root: PathBuf,
    focus_handle: FocusHandle,
    lsp: Entity<LspStore>,
    /// The environment the project's programs run in.
    env: Arc<EnvCell>,
    _env_task: Option<Task<()>>,
    /// The panes, each with its tabs, in no order: `layout` places them.
    panes: Vec<Pane>,
    layout: Layout,
    /// The pane the keys go to, as an index into `panes`.
    focused: usize,
    next_pane: PaneId,
    /// How many times a tab was given the keys, and for each tab what
    /// that count was when it last was: the greater, the later.
    uses: u64,
    used: HashMap<EntityId, u64>,
    /// The views of the panels, made as each is first drawn or asked for.
    user_panels: HashMap<SharedString, Entity<PanelView>>,
    /// The branch the project is on, for the status bar.
    branch: Option<SharedString>,
    /// Where on the window the status bar starts, as last drawn.
    status_bar_left: std::rc::Rc<std::cell::Cell<Option<Pixels>>>,
    _branch_task: Option<Task<()>>,
    /// The example configuration being downloaded.
    _install_task: Option<Task<()>>,
    /// The command `:!` is running, to put what it printed in its tab.
    _shell_task: Option<Task<()>>,
    /// One-line feedback shown in the status bar until the next key.
    pub(crate) message: Option<SharedString>,
    /// The popup that says how to get keys, put away by escape or a click.
    welcome_closed: bool,
    /// Places `ctrl-o` / `ctrl-i` walk through.
    jumps: Vec<(PathBuf, usize)>,
    jump_index: usize,
    /// The lists of places `locations.next` and the like go through.
    pub(crate) places: Places,
    /// The editor programs were last told about, and how it was then.
    seen: Option<Seen>,
    /// How many panes a program is in (`with-pane`) one inside another:
    /// while in any, what changes is not the file being edited's.
    entered: usize,
    /// Keep what is open as the project's session on quitting: it was
    /// opened with no files named, as it would be restored.
    keeps_session: bool,
    /// What is open as the session was last kept, or as it was read, and
    /// the keeping of it a moment after it changes.
    session_shape: Option<Saved>,
    _session_task: Option<Task<()>>,
    /// Quitting, with what is unsaved let go: nothing is to save it now,
    /// as the window losing the keys on its way out would have it.
    closing: bool,
    /// The `:` line for when a panel has the keyboard, which has no line
    /// of its own: made the first time it is opened.
    line: Option<Entity<Editor>>,
    /// What had the keyboard before the line took it, to give it back.
    line_return: Option<FocusHandle>,
    _subscriptions: Vec<Subscription>,
}

/// A pane of the window: tabs of editors and terminals, one of them
/// shown. A tab is in one pane only, so that a file has one buffer.
struct Pane {
    id: PaneId,
    tabs: Vec<Item>,
    active: usize,
    /// The tab last shown, which `active` stops pointing at while tabs
    /// come and go.
    shown: Option<Item>,
    /// The tab shown before that one, for `ctrl-^` to go back to.
    alternate: Option<Item>,
}

impl Pane {
    fn new(id: PaneId, tabs: Vec<Item>, active: usize) -> Self {
        Pane {
            id,
            tabs,
            active,
            shown: None,
            alternate: None,
        }
    }

    /// `item` is the tab shown now: the one shown before it is the
    /// alternate, while it is still a tab here.
    fn show(&mut self, item: &Item) {
        let before = self.shown.replace(item.bare());
        if let Some(before) = before
            && before != *item
            && self.tabs.contains(&before)
        {
            self.alternate = Some(before);
        }
        let gone = |tab: &Item| tab == item || !self.tabs.contains(tab);
        if self.alternate.as_ref().is_some_and(gone) {
            self.alternate = None;
        }
    }
}

/// What became of a file `Workspace::open` was asked to open.
enum Opened {
    Editor(Entity<Editor>),
    /// A program's `open-with` function was called with it.
    ByProgram,
    /// It could not be read: the status bar says why.
    Failed,
}

/// What a tab has.
#[derive(Clone)]
pub(crate) enum Item {
    Editor(Entity<Editor>),
    Terminal {
        view: Entity<TermView>,
        /// In normal mode: a copy of what went by, in an editor, which the
        /// tab shows and the keys go to instead.
        normal: Option<Entity<Editor>>,
    },
    /// A panel for tabs, `open-panel-tab`'s.
    Panel(Entity<PanelView>),
}

/// A tab is the same tab whatever mode its terminal is in.
impl PartialEq for Item {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Item::Editor(a), Item::Editor(b)) => a == b,
            (Item::Terminal { view: a, .. }, Item::Terminal { view: b, .. }) => a == b,
            (Item::Panel(a), Item::Panel(b)) => a == b,
            _ => false,
        }
    }
}

impl Item {
    fn terminal_of(view: Entity<TermView>) -> Self {
        Item::Terminal { view, normal: None }
    }

    /// The tab to know it by later, without the copy a terminal has in
    /// normal mode.
    fn bare(&self) -> Self {
        match self {
            Item::Terminal { view, .. } => Item::terminal_of(view.clone()),
            editor => editor.clone(),
        }
    }

    /// The editor of the tab: its own, or its terminal's in normal mode.
    pub(crate) fn editor(&self) -> Option<&Entity<Editor>> {
        match self {
            Item::Editor(editor) => Some(editor),
            Item::Terminal { normal, .. } => normal.as_ref(),
            Item::Panel(_) => None,
        }
    }

    pub(crate) fn terminal(&self) -> Option<&Entity<TermView>> {
        match self {
            Item::Terminal { view, .. } => Some(view),
            Item::Editor(_) | Item::Panel(_) => None,
        }
    }

    pub(crate) fn panel(&self) -> Option<&Entity<PanelView>> {
        match self {
            Item::Panel(view) => Some(view),
            Item::Editor(_) | Item::Terminal { .. } => None,
        }
    }

    /// A terminal taking the keys itself, not in normal mode.
    fn live_terminal(&self) -> Option<&Entity<TermView>> {
        match self {
            Item::Terminal { view, normal: None } => Some(view),
            _ => None,
        }
    }

    pub(crate) fn title(&self, cx: &App) -> String {
        match self {
            Item::Editor(editor) => editor.read(cx).title(),
            Item::Terminal { view, .. } => view.read(cx).title(),
            Item::Panel(view) => {
                let view = view.read(cx);
                let title = view.panel_tab().map(|tab| &tab.title);
                title.unwrap_or(view.name()).to_string()
            }
        }
    }

    /// Unsaved work: a terminal's copy, or a panel, is never that.
    fn is_dirty(&self, cx: &App) -> bool {
        match self {
            Item::Editor(editor) => editor.read(cx).is_dirty(),
            Item::Terminal { .. } | Item::Panel(_) => false,
        }
    }

    /// The empty tab there for want of a file.
    fn is_pristine(&self, cx: &App) -> bool {
        match self {
            Item::Editor(editor) => editor.read(cx).is_pristine(),
            Item::Terminal { .. } | Item::Panel(_) => false,
        }
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            Item::Editor(editor)
            | Item::Terminal {
                normal: Some(editor),
                ..
            } => editor.read(cx).focus_handle(cx),
            Item::Terminal { view, normal: None } => view.read(cx).focus_handle(cx),
            Item::Panel(view) => view.read(cx).focus_handle().clone(),
        }
    }

    /// What tells the tab from every other, whatever mode its terminal
    /// is in.
    fn id(&self) -> EntityId {
        match self {
            Item::Editor(editor) => editor.entity_id(),
            Item::Terminal { view, .. } => view.entity_id(),
            Item::Panel(view) => view.entity_id(),
        }
    }

    /// Give it the keys. A panel's go on to its input, if it has one,
    /// unless it has them already: a click in another of its inputs keeps
    /// them there.
    fn focus(&self, window: &mut Window, cx: &mut App) {
        match self {
            Item::Panel(view) => view.update(cx, |view, cx| view.focus_tab(window, cx)),
            item => item.focus_handle(cx).focus(window, cx),
        }
    }

    /// Its tab is going.
    fn close(&self, cx: &mut App) {
        match self {
            Item::Editor(editor) => editor.update(cx, |editor, cx| editor.close(cx)),
            Item::Terminal { view, .. } => view.update(cx, |terminal, _| terminal.close()),
            Item::Panel(_) => {}
        }
    }

    fn view(&self) -> AnyElement {
        match self {
            Item::Editor(editor)
            | Item::Terminal {
                normal: Some(editor),
                ..
            } => editor.clone().into_any_element(),
            Item::Terminal { view, normal: None } => view.clone().into_any_element(),
            Item::Panel(view) => view.clone().into_any_element(),
        }
    }
}

/// What a program is told of a pane: see `(panes)`.
pub(crate) struct PaneInfo {
    pub focused: bool,
    pub scratch: Option<SharedString>,
    pub path: Option<PathBuf>,
    /// The terminal it shows, by its number.
    pub terminal: Option<u64>,
    /// The tab of a panel it shows, by its number.
    pub panel: Option<u64>,
}

/// What a program is told of a tab: see `(tabs)`.
pub(crate) struct TabInfo {
    /// Which pane it is in, from the top left, and which tab of it, both
    /// from 0.
    pub pane: usize,
    pub tab: usize,
    /// It is the tab its pane shows.
    pub shown: bool,
    /// It is the tab being edited.
    pub focused: bool,
    pub path: Option<PathBuf>,
    /// The path from the project's root.
    pub file: Option<String>,
    pub scratch: Option<SharedString>,
    pub terminal: Option<u64>,
    pub panel: Option<u64>,
    pub title: String,
    pub modified: bool,
    /// How many tabs had the keys after it last had them.
    pub used: usize,
}

/// What a program is told of a panel's tab: see `(panel-tabs)`.
pub(crate) struct PanelTabInfo {
    pub id: u64,
    pub name: SharedString,
    pub arg: med_lisp::Value,
    pub title: SharedString,
}

impl PanelTabInfo {
    fn of(view: &Entity<PanelView>, cx: &App) -> Option<Self> {
        let read = view.read(cx);
        let tab = read.panel_tab()?;
        Some(Self {
            id: panel_tab_id(view),
            name: read.name().clone(),
            arg: tab.arg.clone(),
            title: tab.title.clone(),
        })
    }
}

/// What a program is told of a terminal: see `(terminals)`.
pub(crate) struct TerminalInfo {
    pub id: u64,
    pub title: String,
    pub command: Option<String>,
    pub running: bool,
    /// How it exited: its code, or `None` if killed. `None` while running.
    pub exit_code: Option<i32>,
}

/// The number a program knows a terminal by.
pub(crate) fn terminal_id(view: &Entity<TermView>) -> u64 {
    view.entity_id().as_u64()
}

/// The number a program knows a panel's tab by, which its layout is told
/// as `:tab`.
pub(crate) fn panel_tab_id(view: &Entity<PanelView>) -> u64 {
    view.entity_id().as_u64()
}

/// The pane to go back to after `(with-pane)`, and what had the keyboard
/// then: its editor, or a panel.
pub(crate) struct LeftPane {
    id: PaneId,
    focus: Option<FocusHandle>,
}

/// What of an editor the hooks are about: see [`Workspace::editor_changed`].
#[derive(PartialEq)]
struct Seen {
    editor: EntityId,
    version: u64,
    cursor: usize,
    mode: Mode,
    written: u64,
}

/// A diagnostic of any file, for a program to list.
pub(crate) struct FileDiagnostic {
    pub path: PathBuf,
    pub file: String,
    pub line: usize,
    pub col: usize,
    pub severity: u8,
    pub message: String,
    /// What it is from, and what it is called there.
    pub source: Option<String>,
    pub code: Option<String>,
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Workspace {
    /// The project at `root` with `files` open, or with none, what its
    /// session had.
    pub fn new(
        root: PathBuf,
        files: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let session = files.is_empty();
        Self::opening(root, files, session, window, cx)
    }

    /// The project at `root` with `files` open, and with `session`, what
    /// its session had too, which is kept on quitting.
    pub fn opening(
        root: PathBuf,
        files: Vec<PathBuf>,
        session: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let settings = cx.global::<crate::Settings>();
        let (lsp_enabled, project_env) = (settings.lsp, settings.project_env);
        if let Some(file) = &settings.projects_file
            && let Err(error) = crate::projects::remember(file, &root)
        {
            eprintln!("med: could not list the project: {error}");
        }
        let env = match project_env {
            true => Arc::new(EnvCell::default()),
            false => EnvCell::ready(ProjectEnv::inherited()),
        };
        let lsp = cx.new(|_| LspStore::with_env(root.clone(), lsp_enabled, env.clone()));
        // The panels it has up go with it.
        let id = cx.entity_id();
        cx.on_release(move |_, cx| {
            if cx.has_global::<UserPanels>() {
                cx.global_mut::<UserPanels>().forget_window(id);
            }
        })
        .detach();
        let this_one = (window.window_handle(), cx.weak_entity());
        let workspaces = &mut cx.default_global::<Workspaces>().0;
        workspaces.retain(|(_, workspace)| workspace.upgrade().is_some());
        workspaces.push(this_one);

        // Closing the window must not silently drop unsaved work.
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            weak.update(cx, |this, cx| {
                let quitting = this.can_quit(cx);
                if quitting {
                    let session = this.session_on_quit(cx);
                    this.keep_session(session);
                    this.let_unsaved_go(cx);
                }
                quitting
            })
            .unwrap_or(true)
        });

        let subscriptions = vec![
            cx.subscribe_in(
                &lsp,
                window,
                |this, _, event: &LspEvent, window, cx| match event {
                    LspEvent::Status => cx.notify(),
                    // The tabs ask again themselves.
                    LspEvent::InlayHintsRefresh
                    | LspEvent::SemanticTokensRefresh
                    | LspEvent::CodeLensRefresh => {}
                    LspEvent::ApplyEdit(edit) => {
                        this.apply_workspace_edit(edit.clone(), window, cx);
                    }
                    LspEvent::Diagnostics(path) => {
                        let path = med_lisp::Value::from(path.display().to_string());
                        script::run_hook("diagnostics-changed", vec![path], window, cx);
                    }
                    LspEvent::Message(message) => this.set_message(message.clone(), cx),
                    // Not listed by itself: a key meant for the text
                    // would choose an answer.
                    LspEvent::Asked(question) => {
                        let line = question.message.lines().next().unwrap_or_default();
                        let server = &question.server;
                        let asked = format!("{server} asks: {line}  (:workspace.lsp_answer)");
                        this.set_message(asked, cx);
                    }
                    LspEvent::ShowDocument {
                        uri,
                        external,
                        selection,
                    } => this.show_document(uri, *external, *selection, window, cx),
                },
            ),
            cx.observe_window_appearance(window, |_, window, cx| {
                crate::theme::apply(Some(window), cx);
            }),
            // Other colors: the programs are told once, by the window
            // that hears of it first.
            cx.observe_global_in::<crate::theme::Changes>(window, |_, window, cx| {
                let changes = cx.global::<crate::theme::Changes>();
                if changes.told == changes.made {
                    return;
                }
                let made = changes.made;
                cx.global_mut::<crate::theme::Changes>().told = made;
                let name = gpui::component::Theme::global(cx).theme_name().to_string();
                script::run_hook(script::THEME_CHANGED, vec![name.into()], window, cx);
            }),
            // Pick up files changed behind our back when coming to the front;
            // and tell the programs, as one saving on leaving it.
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.sync_with_disk(window, cx);
                    script::run_hook(script::WINDOW_FOCUSED, Vec::new(), window, cx);
                } else {
                    script::run_hook(script::WINDOW_BLURRED, Vec::new(), window, cx);
                }
            }),
        ];
        let mut this = Self {
            root,
            focus_handle: cx.focus_handle(),
            lsp,
            env,
            _env_task: None,
            panes: vec![Pane::new(0, Vec::new(), 0)],
            layout: Layout::Pane(0),
            focused: 0,
            next_pane: 1,
            user_panels: HashMap::new(),
            branch: None,
            status_bar_left: Default::default(),
            _branch_task: None,
            _install_task: None,
            _shell_task: None,
            message: None,
            welcome_closed: false,
            jumps: Vec::new(),
            jump_index: 0,
            places: Places::default(),
            seen: None,
            uses: 0,
            used: HashMap::new(),
            entered: 0,
            keeps_session: session,
            session_shape: None,
            _session_task: None,
            closing: false,
            line: None,
            line_return: None,
            _subscriptions: subscriptions,
        };
        // With no file named, what the project had open when med last quit.
        let (restored, session_problem) = match this.keeps_session {
            true => this.restore_session(window, cx),
            false => (false, None),
        };
        for file in files {
            this.open_path(&file, window, cx);
        }
        if this.tabs().is_empty() {
            this.open_empty(window, cx);
        } else if !restored {
            this.activate(0, window, cx);
        }
        // What the init file had to say, or what was wrong with it; or what
        // opening the files had to say and the unsaved changes kept for
        // other files; or, with no keys bound, how to get some.
        let opening = [
            this.message.take().map(String::from),
            this.left_unsaved_said(cx.entity_id(), cx),
        ];
        let opening = opening.into_iter().flatten().collect::<Vec<_>>().join("; ");
        let said = script::take_message(cx)
            .or(session_problem)
            .or((!opening.is_empty()).then_some(opening))
            .or_else(|| defaults::no_keys_hint(cx));
        // The first window says the last med's panic before all that: it
        // is said once.
        let crashed = match cx.has_global::<crate::crash::Unsaid>() {
            true => cx.global_mut::<crate::crash::Unsaid>().0.take(),
            false => None,
        };
        let crashed = crashed.map(|log| crate::crash::message(&log));
        let said = match (crashed, said) {
            (Some(crashed), Some(said)) => Some(format!("{crashed}; {said}")),
            (crashed, said) => crashed.or(said),
        };
        this.message = said.map(SharedString::from);
        // Kept again a moment after what is open changes, not only on
        // quitting: med may not get to quit.
        this.session_shape = this.session(cx).map(|session| session.shape());
        let keep = cx.observe_self(|this, cx| this.session_may_have_changed(cx));
        this._subscriptions.push(keep);
        this.read_branch(cx);
        if project_env {
            this.load_env(false, cx);
        }
        // The panels have a project to show.
        script::run_hook("opened", Vec::new(), window, cx);
        this
    }

    /// The editor the keys go to: the tab shown in the focused pane, if
    /// it is an editor.
    pub(crate) fn active_editor(&self) -> Option<&Entity<Editor>> {
        self.active_item().and_then(Item::editor)
    }

    /// The tab shown in the focused pane.
    pub(crate) fn active_item(&self) -> Option<&Item> {
        let pane = self.pane();
        pane.tabs.get(pane.active)
    }

    fn pane(&self) -> &Pane {
        &self.panes[self.focused]
    }

    fn pane_mut(&mut self) -> &mut Pane {
        &mut self.panes[self.focused]
    }

    /// The tabs of the focused pane.
    pub(crate) fn tabs(&self) -> &[Item] {
        &self.pane().tabs
    }

    /// Whether a tab of any pane is `editor`'s.
    pub(crate) fn has_editor(&self, editor: &WeakEntity<Editor>) -> bool {
        self.panes
            .iter()
            .flat_map(|pane| &pane.tabs)
            .any(|tab| tab.editor().is_some_and(|tab| tab.downgrade() == *editor))
    }

    /// Open `text`, as `med -` read it from stdin, in a tab of no file,
    /// shown, after every other of the pane (the files given with it
    /// too): `:w name` makes it one. Edited, it is unsaved as a file is.
    pub fn open_text(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Editor> {
        // Its language server once it is a file.
        let lsp = self.lsp.clone();
        let editor = cx.new(|cx| Editor::new(None, text, Some(lsp), cx));
        let last = self.tabs().len().saturating_sub(1);
        if !self.tabs().is_empty() {
            self.activate(last, window, cx);
        }
        self.add_tab(editor.clone(), window, cx);
        editor
    }

    /// Whether a tab of any pane has one of `paths` open.
    pub(crate) fn has_tab_of(&self, paths: &[PathBuf], cx: &App) -> bool {
        self.panes
            .iter()
            .flat_map(|pane| &pane.tabs)
            .any(|tab| match tab {
                Item::Editor(editor) => editor
                    .read(cx)
                    .path
                    .as_ref()
                    .is_some_and(|path| paths.contains(path)),
                Item::Terminal { .. } | Item::Panel(_) => false,
            })
    }

    /// The editors of every pane.
    pub(crate) fn all_editors(&self) -> impl Iterator<Item = &Entity<Editor>> {
        self.panes
            .iter()
            .flat_map(|pane| pane.tabs.iter().filter_map(Item::editor))
    }

    /// Where the editor's tab is that `which` is true of, as (pane, tab):
    /// the focused pane's first.
    fn find_tab(&self, cx: &App, which: impl Fn(&Editor) -> bool) -> Option<(usize, usize)> {
        // Not a terminal's copy in normal mode, which is no file or tab of
        // a program's.
        self.find_item(|item| match item {
            Item::Editor(editor) => which(editor.read(cx)),
            Item::Terminal { .. } | Item::Panel(_) => false,
        })
    }

    /// Where the tab is that `which` is true of, as (pane, tab): the
    /// focused pane's first.
    fn find_item(&self, which: impl Fn(&Item) -> bool) -> Option<(usize, usize)> {
        let order = std::iter::once(self.focused)
            .chain((0..self.panes.len()).filter(|index| *index != self.focused));
        order.into_iter().find_map(|pane| {
            let tabs = &self.panes[pane].tabs;
            let tab = tabs.iter().position(&which)?;
            Some((pane, tab))
        })
    }

    fn pane_index(&self, id: PaneId) -> Option<usize> {
        self.panes.iter().position(|pane| pane.id == id)
    }

    fn any_dirty(&self, cx: &App) -> bool {
        self.all_editors().any(|tab| tab.read(cx).is_dirty())
    }

    /// False (with an explanation in the status bar) while there is unsaved
    /// work.
    fn can_quit(&mut self, cx: &mut Context<Self>) -> bool {
        if self.any_dirty(cx) {
            self.set_message("Unsaved changes: :wa to save, :qa! to discard", cx);
            false
        } else {
            true
        }
    }

    /// Files may have changed underneath us (another program, a git
    /// command): reload clean buffers, and tell the panels.
    /// Download the example configuration from `source` into `dir`, and
    /// run its init file once it is there, as `:install_default_config`
    /// does with the configuration directory. Files that are there already
    /// are only overwritten if `overwrite`.
    pub(crate) fn install_default_config(
        &mut self,
        dir: &Path,
        source: Source,
        overwrite: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Refused before anything is downloaded.
        if let Err(error) = defaults::check_existing(dir, overwrite) {
            self.install_failed(dir, &source, overwrite, error, cx);
            return;
        }
        match &source {
            Source::GitHub(git_ref) => self.set_message(
                format!(
                    "Downloading the example configuration from github.com/{}@{git_ref}",
                    defaults::REPOSITORY
                ),
                cx,
            ),
            #[cfg(test)]
            Source::Dir(_) => {}
        }
        let dir = dir.to_path_buf();
        let install = cx.background_spawn({
            let (dir, source) = (dir.clone(), source.clone());
            async move { defaults::install_default_config(&dir, &source, overwrite) }
        });
        self._install_task = Some(cx.spawn_in(window, async move |this, cx| {
            let installed = install.await;
            this.update_in(cx, |this, window, cx| match installed {
                Ok(()) => {
                    script::run_init(&dir.join("init.mlisp"), cx);
                    let wrote = format!("Wrote the example configuration to {}", dir.display());
                    let missing = cx
                        .global::<script::Script>()
                        .plugins
                        .iter()
                        .any(|plugin| !plugin.installed);
                    if missing {
                        // Its plugins are not here yet: what would be
                        // installed is listed, for `!` to install.
                        script::take_message(cx);
                        this.run_command("plugin.install", &Args::default(), window, cx);
                        return;
                    }
                    let message = script::take_message(cx).unwrap_or(wrote);
                    this.set_message(message, cx);
                    // The panels it defined have a project to show.
                    script::run_hook("opened", Vec::new(), window, cx);
                }
                Err(error) => this.install_failed(&dir, &source, overwrite, error, cx),
            })
            .ok();
        }));
    }

    fn install_failed(
        &mut self,
        dir: &Path,
        source: &Source,
        overwrite: bool,
        error: InstallError,
        cx: &mut Context<Self>,
    ) {
        let message = defaults::install_error(dir, source, overwrite, error, Asked::Ex);
        self.set_message(message, cx);
    }

    fn sync_with_disk(&mut self, window: &Window, cx: &mut Context<Self>) {
        let mut both = Vec::new();
        for tab in self.all_editors().cloned().collect::<Vec<_>>() {
            let changed = tab.update(cx, |editor, cx| {
                let both = editor.reload_if_changed(cx);
                // A commit or a checkout moves HEAD.
                editor.reread_git_base(cx);
                both.then(|| editor.path.clone()).flatten()
            });
            if let Some(path) = changed
                && !both.contains(&path)
            {
                both.push(path);
            }
        }
        self.files_changed(window, cx);
        // Changed there and here: `:w` would refuse, and say why, but not
        // until it is typed.
        if !both.is_empty() {
            let names: Vec<String> = both.iter().map(|path| self.relative(path)).collect();
            let have = if names.len() == 1 { "has" } else { "have" };
            let message = format!(
                "{} changed on disk, and {have} changes here too",
                names.join(", ")
            );
            self.set_message(message, cx);
        }
    }

    /// What is on disk is no longer what it was.
    fn files_changed(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.read_branch(cx);
        // The pictures panels show may be among them.
        let tabs = self.panes.iter().flat_map(|pane| &pane.tabs);
        let panels: Vec<Entity<PanelView>> = self
            .user_panels
            .values()
            .chain(tabs.filter_map(Item::panel))
            .cloned()
            .collect();
        for panel in panels {
            panel.update(cx, |panel, cx| panel.forget_changed_images(cx));
        }
        script::run_hook("files-changed", Vec::new(), window, cx);
    }

    /// Ask git which branch the project is on.
    fn read_branch(&mut self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let branch = cx.background_spawn(async move {
            let head = med_git::Repo::discover(&root)?.head().ok()?;
            Some(head.name).filter(|name| !name.is_empty())
        });
        self._branch_task = Some(cx.spawn(async move |this, cx| {
            let branch = branch.await.map(SharedString::from);
            this.update(cx, |this, cx| {
                this.branch = branch;
                cx.notify();
            })
            .ok();
        }));
    }

    pub(crate) fn focus_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active_item() {
            Some(item) => item.focus(window, cx),
            None => self.focus_handle.focus(window, cx),
        }
        cx.notify();
    }

    // ---- the `:` line of the workspace -----------------------------------

    /// Open the `:` line for the pane being edited, wherever the keyboard
    /// is. In the editor being edited, its own line, which knows its
    /// lines; elsewhere (a panel's tab, a panel with the keyboard) the
    /// workspace's, which takes the keyboard until it is done. `text` is
    /// on the line to start with, as if it had been typed.
    fn open_command_line(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.active_editor().cloned()
            && editor.focus_handle(cx).is_focused(window)
        {
            editor.update(cx, |editor, cx| editor.open_ex_line(text, cx));
            return;
        }
        let line = match &self.line {
            Some(line) => line.clone(),
            None => {
                let line = cx.new(Editor::line_only);
                line.update(cx, |line, _| line.root = Some(self.root.clone()));
                self._subscriptions
                    .push(cx.subscribe_in(&line, window, Self::on_line_event));
                // Clicked away from, it is put away, as escape does.
                let handle = line.focus_handle(cx);
                self._subscriptions
                    .push(cx.on_blur(&handle, window, |this, window, cx| {
                        this.put_line_away(window, cx);
                    }));
                self.line = Some(line.clone());
                line
            }
        };
        let handle = line.focus_handle(cx);
        if !handle.is_focused(window) {
            self.line_return = window.focused(cx);
        }
        line.update(cx, |line, cx| line.open_ex_line(text, cx));
        handle.focus(window, cx);
        cx.notify();
    }

    /// The workspace's `:` line, while it is open.
    fn open_line(&self, cx: &App) -> Option<&Entity<Editor>> {
        self.line
            .as_ref()
            .filter(|line| line.read(cx).vim.cmdline().is_some())
    }

    /// The editor whose `:` line the status bar shows: the workspace's
    /// while it is open, else the one being edited.
    fn cmdline_editor(&self, cx: &App) -> Option<&Entity<Editor>> {
        self.open_line(cx).or_else(|| self.active_editor())
    }

    fn on_line_event(
        &mut self,
        _: &Entity<Editor>,
        event: &EditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            // The keyboard goes back first, for the command to act on
            // the pane it came from, and to move it on (`:e` to the file
            // it opens).
            EditorEvent::Ex { range, line } => {
                self.give_back_keys(window, cx);
                self.run_ex(line, *range, window, cx);
            }
            EditorEvent::Operate { .. } => {}
            EditorEvent::Command { name, args } => self.run_command(name, args, window, cx),
            EditorEvent::Message(message) => self.set_message(message.clone(), cx),
            EditorEvent::Changed => {
                if self.open_line(cx).is_none() {
                    self.give_back_keys(window, cx);
                }
                cx.notify();
            }
            _ => {}
        }
    }

    /// The line is done with: the keyboard goes back to what had it,
    /// unless it has gone somewhere else already.
    fn give_back_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let back = self.line_return.take();
        let Some(line) = &self.line else {
            return;
        };
        if !line.focus_handle(cx).is_focused(window) {
            return;
        }
        match back {
            Some(back) => back.focus(window, cx),
            None => self.focus_editor(window, cx),
        }
    }

    /// Close the workspace's `:` line, as escape does, if it is open.
    fn put_line_away(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(line) = self.open_line(cx).cloned() {
            line.update(cx, |line, cx| line.press(med_vim::Key::Esc, cx));
        }
        self.give_back_keys(window, cx);
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// The project's language servers.
    pub(crate) fn lsp(&self) -> Entity<LspStore> {
        self.lsp.clone()
    }

    /// The environment the project's programs run in, for a background
    /// thread to wait for.
    pub(crate) fn env(&self) -> Arc<EnvCell> {
        self.env.clone()
    }

    /// Work the project's environment out again, in the background: the
    /// language servers start in it once it is there, and programs that
    /// `spawn` meanwhile wait for it.
    /// `reloaded` says so in the status bar once it is there.
    fn load_env(&mut self, reloaded: bool, cx: &mut Context<Self>) {
        self.env.clear();
        let root = self.root.clone();
        let (tx, rx) = futures::channel::oneshot::channel();
        // Not the executor's: direnv evaluating a flake can take minutes.
        let spawned = std::thread::Builder::new()
            .name("med-env".into())
            .spawn(move || {
                let _ = tx.send(env::load(&root));
            });
        if let Err(error) = spawned {
            self.env.set(ProjectEnv::inherited());
            self.set_message(
                format!("Could not load the project environment: {error}"),
                cx,
            );
            return;
        }
        self._env_task = Some(cx.spawn(async move |this, cx| {
            let loaded = rx.await.unwrap_or_else(|_| env::Loaded {
                env: ProjectEnv::inherited(),
                problems: vec!["loading the project environment stopped".into()],
            });
            let _ = this.update(cx, |this, cx| {
                this.env.set(loaded.env);
                this.lsp.update(cx, |lsp, cx| lsp.env_ready(cx));
                let problems = loaded.problems.join("; ");
                let message = match (&this.message, problems.is_empty()) {
                    (_, true) if reloaded => Some("Loaded the project environment".into()),
                    (_, true) => None,
                    // What the init file said stays.
                    (Some(said), false) if !reloaded => Some(format!("{said}; {problems}")),
                    (_, false) => Some(problems),
                };
                if let Some(message) = message {
                    this.message = Some(message.into());
                }
                cx.notify();
            });
        }));
    }

    /// `:workspace.reload_env`: the environment again, and every language
    /// server started anew in it.
    fn reload_env(&mut self, cx: &mut Context<Self>) {
        let project_env = cx.global::<crate::Settings>().project_env;
        self.lsp.update(cx, |lsp, cx| lsp.restart(cx));
        if project_env {
            self.load_env(true, cx);
        } else {
            self.env.set(ProjectEnv::inherited());
        }
        for editor in self.all_editors().cloned().collect::<Vec<_>>() {
            editor.update(cx, |editor, cx| editor.reopen_in_lsp(cx));
        }
        self.set_message(
            match project_env {
                true => "Loading the project environment",
                false => "project-env is off: restarted the language servers in med's environment",
            },
            cx,
        );
    }

    /// Show what a language server asked to have shown: a file in a tab,
    /// at what it selected of it, or else what the system opens `uri` with.
    fn show_document(
        &mut self,
        uri: &lsp::Uri,
        external: bool,
        selection: Option<lsp::Range>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match uri_to_path(uri).filter(|_| !external) {
            Some(path) => match selection {
                Some(range) => self.open_location(&path, range.start, window, cx),
                None => {
                    self.open_path(&path, window, cx);
                }
            },
            None => cx.open_url(uri.as_str()),
        }
    }

    /// A tab with what the language servers said: see `LspStore::log_text`.
    fn lsp_log(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut text = self.lsp.read(cx).log_text();
        if text.is_empty() {
            text = "The language servers have said nothing.\n".to_string();
        }
        self.open_scratch(LSP_LOG, Some(&text), None, window, cx);
    }

    /// List the answers to the oldest thing a language server asked and
    /// was not answered, over the file being edited.
    fn lsp_answer(&mut self, cx: &mut Context<Self>) {
        let Some(question) = self.lsp.read(cx).questions().first().cloned() else {
            self.set_message("No language server waits for an answer", cx);
            return;
        };
        let Some(editor) = self.active_editor().cloned() else {
            self.set_message("The answers are listed over a file: go to one first", cx);
            return;
        };
        let store = self.lsp.clone();
        editor.update(cx, |editor, cx| editor.offer_answers(store, &question, cx));
    }

    pub(crate) fn set_message(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.message = Some(message.into());
        cx.notify();
    }

    /// The window's title: what is being edited, and the editor's name.
    fn title(&self, cx: &App) -> String {
        if let Some(terminal) = self.active_item().and_then(Item::live_terminal) {
            return format!("{} — med", terminal.read(cx).title());
        }
        if let Some(panel @ Item::Panel(_)) = self.active_item() {
            return format!("{} — med", panel.title(cx));
        }
        let Some(editor) = self.active_editor().map(|editor| editor.read(cx)) else {
            return "med".to_string();
        };
        match (&editor.scratch, &editor.path) {
            (Some(scratch), _) => format!("{} — med", scratch.name),
            (None, Some(path)) => format!("{} — med", self.relative(path)),
            (None, None) => "med".to_string(),
        }
    }

    /// The project's directory as the title bar shows it, home as `~`:
    /// `~/code/med`.
    pub(crate) fn directory(&self) -> String {
        tilde(&self.root.display().to_string())
    }

    /// What the window's own bars show, for a program's bar to draw from:
    /// see "The bars" in docs/lisp.md.
    pub(crate) fn bar_vars(&self, cx: &App) -> Vec<(&'static str, Value)> {
        let text = |text: Option<String>| {
            text.filter(|t| !t.is_empty())
                .map_or(Value::Nil, Value::from)
        };
        let lsp = self.lsp.read(cx);
        let (errors, warnings) = lsp.diagnostic_counts();
        let mut vars = vec![
            ("title", Value::from(self.title(cx))),
            ("directory", Value::from(self.directory())),
            (
                "message",
                text(self.message.as_ref().map(|m| m.to_string())),
            ),
            ("branch", text(self.branch.as_ref().map(|b| b.to_string()))),
            ("errors", Value::from(errors as i64)),
            ("warnings", Value::from(warnings as i64)),
        ];
        // The workspace's own `:` line, open where there is no editor's
        // (a panel has the keyboard): a command line all the same.
        let line_open = self.open_line(cx).is_some();
        let Some(editor) = self.active_editor().map(|editor| editor.read(cx)) else {
            if line_open {
                let mode = Mode::Command;
                vars.extend([
                    ("mode", Value::symbol(crate::buffer_api::mode_name(mode))),
                    ("mode-label", Value::from(mode.label())),
                ]);
                vars.extend(self.cmdline_vars(cx));
            }
            return vars;
        };
        let (line, col) = editor.cursor_position();
        let mode = if line_open {
            Mode::Command
        } else {
            editor.vim.mode
        };
        vars.extend([
            ("mode", Value::symbol(crate::buffer_api::mode_name(mode))),
            ("mode-label", Value::from(mode.label())),
            (
                "path",
                text(editor.path.as_deref().map(|path| self.relative(path))),
            ),
            (
                "scratch",
                text(editor.scratch.as_ref().map(|s| s.name.to_string())),
            ),
            ("modified", Value::from(editor.is_dirty())),
            ("line", Value::from(line as i64)),
            ("col", Value::from(col as i64)),
            ("language", Value::from(editor.language_name())),
        ]);
        vars.extend(self.cmdline_vars(cx));
        vars.extend([
            ("pending", text(Some(editor.vim.pending_display()))),
            ("recording", text(editor.vim.recording().map(String::from))),
            (
                "diagnostic",
                text(
                    editor
                        .diagnostic_at_cursor()
                        .and_then(|d| d.message.lines().next().map(str::to_string)),
                ),
            ),
            (
                "lsp",
                text(editor.path.as_deref().and_then(|path| lsp.status(path))),
            ),
        ]);
        vars
    }

    /// The `:` line for a bar: whole, on each side of its cursor, which
    /// `:cmdline` is the two of, and what the input method is composing
    /// there. All nil while no line is open.
    fn cmdline_vars(&self, cx: &App) -> [(&'static str, Value); 4] {
        let editor = self.cmdline_editor(cx).map(|editor| editor.read(cx));
        let open = editor.and_then(|editor| Some((editor, editor.vim.cmdline()?)));
        let Some((editor, (kind, text))) = open else {
            return [
                ("cmdline", Value::Nil),
                ("cmdline-before", Value::Nil),
                ("cmdline-after", Value::Nil),
                ("cmdline-preedit", Value::Nil),
            ];
        };
        let at = editor.vim.cmdline_cursor().unwrap_or(text.len());
        let (head, tail) = text.split_at(at.min(text.len()));
        let preedit = editor.cmdline_preedit.clone().filter(|t| !t.is_empty());
        [
            ("cmdline", Value::from(format!("{kind}{text}"))),
            ("cmdline-before", Value::from(format!("{kind}{head}"))),
            ("cmdline-after", Value::from(tail)),
            ("cmdline-preedit", preedit.map_or(Value::Nil, Value::from)),
        ]
    }

    fn relative(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .display()
            .to_string()
    }

    // ---- tabs ----------------------------------------------------------

    /// Show the tab `index` of the focused pane, and give it the keys.
    fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.pane_mut();
        if pane.tabs.is_empty() {
            pane.active = 0;
            pane.shown = None;
            pane.alternate = None;
            window.set_window_title("med");
            self.focus_handle.focus(window, cx);
            cx.notify();
            return;
        }
        pane.active = index.min(pane.tabs.len() - 1);
        let item = pane.tabs[pane.active].clone();
        pane.show(&item);
        // A program at work in another pane does not use its tabs: the
        // keys go back to where they were.
        if self.entered == 0 {
            self.uses += 1;
            self.used.insert(item.id(), self.uses);
        }
        item.focus(window, cx);
        window.set_window_title(&self.title(cx));
        self.editor_changed(window, cx);
        cx.notify();
    }

    /// Tell the programs that asked what is new about the file being
    /// edited: that it is another one, or that its text, its cursor or its
    /// mode changed.
    fn editor_changed(&mut self, window: &Window, cx: &mut Context<Self>) {
        // A program is drawing in another pane: the keys' pane is told of
        // once it is back.
        if self.entered > 0 {
            return;
        }
        let Some(editor) = self.active_editor().cloned() else {
            self.seen = None;
            script::set_language_up(cx.entity_id(), None, cx);
            return;
        };
        let (now, path, language) = {
            let read = editor.read(cx);
            let now = Seen {
                editor: editor.entity_id(),
                version: read.buf.version(),
                cursor: read.vim.cursor,
                mode: read.vim.mode,
                written: read.written,
            };
            (now, read.path.clone(), read.language_name().to_string())
        };
        // As it is now: a file saved under another name may be of another.
        script::set_language_up(cx.entity_id(), Some(&language), cx);
        if self.seen.as_ref() == Some(&now) {
            return;
        }
        let before = self.seen.replace(now);
        let now = self.seen.as_ref().expect("just set");
        let same = before.as_ref().filter(|before| before.editor == now.editor);
        let (text, cursor, mode, written) = match same {
            Some(before) => (
                before.version != now.version,
                before.cursor != now.cursor,
                before.mode != now.mode,
                before.written != now.written,
            ),
            None => (
                false,
                true,
                before.as_ref().is_none_or(|before| before.mode != now.mode),
                false,
            ),
        };
        let mode_now = med_lisp::Value::symbol(crate::buffer_api::mode_name(now.mode));
        if same.is_none() {
            let value = path.as_ref().map_or(med_lisp::Value::Nil, |path| {
                med_lisp::Value::from(path.display().to_string())
            });
            script::run_hook("buffer-entered", vec![value], window, cx);
            script::run_filetype(path.as_deref(), &language, window, cx);
        }
        if text {
            script::run_hook("buffer-changed", Vec::new(), window, cx);
        }
        if written && let Some(path) = &path {
            let value = med_lisp::Value::from(path.display().to_string());
            script::run_hook("buffer-written", vec![value], window, cx);
        }
        if mode {
            script::run_hook("mode-changed", vec![mode_now], window, cx);
        }
        if cursor {
            script::run_hook("cursor-moved", Vec::new(), window, cx);
        }
    }

    /// What the language servers say of every file, the worst first in
    /// each, files in the order of their paths.
    pub(crate) fn all_diagnostics(&self, cx: &App) -> Vec<FileDiagnostic> {
        let store = self.lsp.read(cx);
        let mut found = Vec::new();
        for (path, diagnostics) in store.all_diagnostics() {
            let file = self.relative(path);
            let place = |line, col, severity, message: &str, source, code| FileDiagnostic {
                path: path.clone(),
                file: file.clone(),
                line,
                col,
                severity,
                message: message.lines().next().unwrap_or_default().to_string(),
                source,
                code,
            };
            // In a tab they are where they went with the text since the
            // server said them. A tab that has not yet taken what the
            // server said, as one just opened, has another count of them.
            let open = (self.all_editors().map(|editor| editor.read(cx)))
                .find(|editor| editor.path.as_ref() == Some(path))
                .filter(|editor| editor.diagnostics().len() == diagnostics.len());
            match open {
                Some(editor) => found.extend(editor.diagnostics().iter().map(|d| {
                    let at = editor.buf.offset_to_point(d.start);
                    let (source, code) = (d.source.clone(), d.code.clone());
                    place(at.row, at.col, d.severity, &d.message, source, code)
                })),
                None => found.extend(diagnostics.iter().map(|d| {
                    let severity = match d.severity {
                        Some(lsp::DiagnosticSeverity::ERROR) | None => 1,
                        Some(lsp::DiagnosticSeverity::WARNING) => 2,
                        Some(lsp::DiagnosticSeverity::INFORMATION) => 3,
                        _ => 4,
                    };
                    let code = d.code.as_ref().map(|code| match code {
                        lsp::NumberOrString::Number(number) => number.to_string(),
                        lsp::NumberOrString::String(name) => name.clone(),
                    });
                    let at = d.range.start;
                    let (line, col) = (at.line as usize, at.character as usize);
                    place(line, col, severity, &d.message, d.source.clone(), code)
                })),
            }
        }
        found.sort_by(|a, b| {
            (&a.path, a.severity, a.line, a.col).cmp(&(&b.path, b.severity, b.line, b.col))
        });
        found
    }

    /// Open `path` in a tab (or switch to the tab that already has it).
    /// `None` if it cannot be read, or a program's `open-with` opens it.
    pub fn open_path(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Editor>> {
        match self.open(path, true, window, cx) {
            Opened::Editor(editor) => Some(editor),
            Opened::ByProgram | Opened::Failed => None,
        }
    }

    /// Open `path` in an editor even if `open-with` has a function for
    /// files like it. True if it was.
    pub(crate) fn open_as_text(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        matches!(self.open(path, false, window, cx), Opened::Editor(_))
    }

    /// Open `path`: in the tab that already has it, by the function
    /// `open-with` gave for files like it if `by_program`, or in a new
    /// editor.
    fn open(
        &mut self,
        path: &Path,
        by_program: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Opened {
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root.join(path)
        };
        let path = path.canonicalize().unwrap_or(path);
        // A file already open as text stays that way.
        if let Some((pane, tab)) =
            self.find_tab(cx, |editor| editor.path.as_deref() == Some(path.as_path()))
        {
            let index = self.bring_tab(pane, tab, window, cx);
            self.activate(index, window, cx);
            return match self.tabs().get(index).and_then(Item::editor) {
                Some(editor) => Opened::Editor(editor.clone()),
                None => Opened::Failed,
            };
        }
        if by_program && let Some(function) = script::opener(&path, cx) {
            let path = path.display().to_string();
            script::call_later(function, vec![path.into()], window, cx);
            return Opened::ByProgram;
        }
        let Some(editor) = self.read_file(path, cx) else {
            return Opened::Failed;
        };
        self.add_tab(editor.clone(), window, cx);
        Opened::Editor(editor)
    }

    /// An editor of the file at `path`, which is absolute, not yet in a
    /// pane or watched. `None`, said in the status bar, if it cannot be
    /// read: a path that is not there is a new file.
    fn read_file(&mut self, path: PathBuf, cx: &mut Context<Self>) -> Option<Entity<Editor>> {
        let text = match std::fs::read(&path) {
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(text) => text,
                Err(_) => {
                    self.set_message(
                        format!("{}: not a UTF-8 text file", self.relative(&path)),
                        cx,
                    );
                    return None;
                }
            },
            // A path that does not exist yet is a new file.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => {
                self.set_message(format!("{}: {error}", self.relative(&path)), cx);
                return None;
            }
        };
        let lsp = self.lsp.clone();
        let editor = cx.new(|cx| Editor::new(Some(path), &text, Some(lsp), cx));
        // The places of the lists that are in it are where the file has
        // them, and from now on where the text does.
        editor.update(cx, |editor, _| {
            for list in self.places.lists() {
                anchor_places(editor, list);
            }
        });
        // What a med that stopped left unsaved of it.
        if let Some(message) = editor.update(cx, |editor, cx| editor.take_up_unsaved(cx)) {
            self.set_message(message, cx);
        }
        Some(editor)
    }

    /// Go to the tab of a program's text called `name`, or make one. Given
    /// `text`, that is what the tab has from now on, as written; given
    /// `on_save`, that is what `:w` calls.
    /// `:registers`: list the registers that hold text in the tab
    /// [`REGISTERS_TAB`], one to a line: `"`, its name, its text. A line
    /// break in the text is shown as `^J` and a tab as `^I`. `names` are
    /// the registers to list; with none, all of them.
    fn show_registers(&mut self, names: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor().cloned() else {
            return;
        };
        let wanted: Vec<char> = names
            .chars()
            .filter(|c| !c.is_whitespace())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        let mut page = String::new();
        let registers = editor.update(cx, |editor, cx| editor.registers(cx));
        for (name, register) in registers {
            if !wanted.is_empty() && !wanted.contains(&name) {
                continue;
            }
            let text = register.text.replace('\n', "^J").replace('\t', "^I");
            page.push_str(&format!("\"{name}   {text}\n"));
        }
        if page.is_empty() {
            let message = match wanted.is_empty() {
                true => "No register holds text",
                false => "Those registers hold no text",
            };
            self.set_message(message, cx);
            return;
        }
        self.open_scratch(REGISTERS_TAB, Some(&page), None, window, cx);
        if let Some(editor) = self.active_editor().cloned() {
            editor.update(cx, |editor, cx| editor.goto_offset(0, cx));
        }
    }

    pub(crate) fn open_scratch(
        &mut self,
        name: &str,
        text: Option<&str>,
        on_save: Option<med_lisp::Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found = self.find_tab(cx, |editor| {
            let scratch = editor.scratch.as_ref();
            scratch.is_some_and(|scratch| scratch.name == name)
        });
        let index = match found {
            Some((pane, tab)) => self.bring_tab(pane, tab, window, cx),
            None => {
                // As much room as the tab it is opened over, until drawn: a
                // layout is laid out for that, most often rightly.
                let room = self.active_editor().and_then(|e| e.read(cx).view_cells);
                let editor = cx.new(|cx| {
                    let mut editor = Editor::new(None, "", None, cx);
                    editor.view_cells = room;
                    editor.scratch = Some(Scratch {
                        name: SharedString::from(name.to_string()),
                        on_save: None,
                    });
                    editor
                });
                self.add_tab(editor, window, cx);
                self.pane().active
            }
        };
        let Some(editor) = self.tabs()[index].editor().cloned() else {
            return;
        };
        editor.update(cx, |editor, cx| {
            if let Some(on_save) = on_save
                && let Some(scratch) = &mut editor.scratch
            {
                scratch.on_save = Some(on_save);
            }
            if let Some(text) = text {
                // The program's own text now, not a layout's.
                editor.forget_view(cx);
                editor.replace_text(text, cx);
            }
        });
        self.activate(index, window, cx);
    }

    /// Call the program's tab of text being edited `name`, in its place:
    /// its text, its cursor, what there is to undo and what `:w` calls stay
    /// as they are. Not when the tab being edited is no program's, or
    /// another has the name.
    pub(crate) fn rename_scratch(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(editor) = self.active_editor().cloned() else {
            return Err("rename-scratch: the tab being edited is no program's".into());
        };
        let Some(old) = editor.read(cx).scratch.as_ref().map(|it| it.name.clone()) else {
            return Err("rename-scratch: the tab being edited is no program's".into());
        };
        if old.as_ref() == name {
            return Ok(());
        }
        let taken = self.find_tab(cx, |other| {
            let scratch = other.scratch.as_ref();
            scratch.is_some_and(|scratch| scratch.name == name)
        });
        if taken.is_some() {
            return Err(format!("rename-scratch: a tab is called {name} already"));
        }
        editor.update(cx, |editor, cx| {
            if let Some(scratch) = &mut editor.scratch {
                scratch.name = SharedString::from(name.to_string());
            }
            cx.notify();
        });
        window.set_window_title(&self.title(cx));
        cx.notify();
        Ok(())
    }

    /// Go to the preview of the Markdown file being edited; with none, open
    /// one in a pane split off to the right, the keys staying with the
    /// file. From a preview, go back to its file.
    fn markdown_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(active) = self.active_editor().cloned() else {
            return;
        };
        if let Some(preview) = &active.read(cx).preview {
            match active.read(cx).preview_source() {
                Some(source) => self.follow(&Item::Editor(source), window, cx),
                None => {
                    let path = preview.source_path.clone();
                    self.open_path(&path, window, cx);
                }
            }
            return;
        }
        let editor = active.read(cx);
        let Some(path) = editor.path.clone() else {
            self.set_message("Only a file has a preview", cx);
            return;
        };
        if editor.language_name() != "markdown" {
            let message = format!("{} is not Markdown", self.relative(&path));
            self.set_message(message, cx);
            return;
        }
        let found = self.find_tab(cx, |editor| {
            let preview = editor.preview.as_ref();
            preview.is_some_and(|preview| preview.source_path == path)
        });
        match found {
            // Where it is, in whichever pane: beside the file, it stays.
            Some((pane, tab)) => {
                let preview = self.panes[pane].tabs[tab].clone();
                if let Some(editor) = preview.editor() {
                    editor.update(cx, |preview, cx| preview.link_preview(&active, cx));
                }
                self.follow(&preview, window, cx);
            }
            None => {
                let preview = cx.new(|cx| Editor::preview_of(&active, path, cx));
                self.watch(&preview, window, cx);
                self.split_with(Axis::Row, Item::Editor(preview), window, cx);
                self.follow(&Item::Editor(active), window, cx);
            }
        }
    }

    /// `:terminal`: from a terminal, back to the pane before; else to the
    /// terminal there is, or a new one in a pane split off below, in the
    /// project's root and its environment. Given `command`, or with
    /// `new`, a new one, running `command` if given rather than the shell.
    fn terminal(
        &mut self,
        command: Option<String>,
        new: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if command.is_none()
            && !new
            && self
                .active_item()
                .is_some_and(|item| item.terminal().is_some())
        {
            self.leave_terminal(window, cx);
            return;
        }
        let cwd = self.root.clone();
        let split = cx.global::<crate::Settings>().terminal_split;
        self.open_terminal(command, cwd, new, split, window, cx);
    }

    /// `:!command`: `command` run by the project's `$SHELL`, in the
    /// project's root and environment, and what it prints, stdout and
    /// stderr in the order they came, in the tab [`SHELL_OUTPUT`] of the
    /// pane being edited, once it is done. The tab says it is running
    /// until then; a `:!` run meanwhile takes the tab over.
    fn shell(&mut self, command: String, window: &mut Window, cx: &mut Context<Self>) {
        if command.is_empty() {
            self.set_message("Give :! a command to run, as in :!cargo test", cx);
            return;
        }
        let header = format!("$ {command}\n\n");
        let running = format!("{header}Running…\n");
        self.open_scratch(SHELL_OUTPUT, Some(&running), None, window, cx);
        let env = self.env.clone();
        let root = self.root.clone();
        let (tx, rx) = futures::channel::oneshot::channel();
        // Not the executor's: the command, and the environment it waits
        // for, can take minutes.
        let spawned = std::thread::Builder::new().name("med-shell".into()).spawn({
            let command = command.clone();
            move || {
                let _ = tx.send(run_shell(&env.wait(), &command, &root));
            }
        });
        if let Err(error) = spawned {
            self.set_message(format!("Could not run {command}: {error}"), cx);
            return;
        }
        self._shell_task = Some(cx.spawn(async move |this, cx| {
            let ran = rx
                .await
                .unwrap_or_else(|_| Err("it stopped before it was done".into()));
            let _ = this.update(cx, |this, cx| this.shell_done(&command, &header, ran, cx));
        }));
    }

    /// `:{range}!command`: give the lines `first..=last` of the file being
    /// edited to the command, and put what it prints in their place, as
    /// one step to undo. A command that fails changes nothing: the status
    /// bar shows the first line of what it said was wrong.
    fn filter(&mut self, (first, last): (usize, usize), command: String, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor().cloned() else {
            self.set_message("No file to give the lines of", cx);
            return;
        };
        if command.is_empty() {
            self.set_message("Give :! a command to run, as in :%!sort", cx);
            return;
        }
        let (input, version) = editor.read_with(cx, |editor, _| {
            let buf = &editor.buf;
            let last = last.min(buf.last_line());
            let lines = buf.line_start(first)..buf.line_end(last) + 1;
            (buf.slice_string(lines), buf.version())
        });
        let ran = self.run_in_shell(command.clone(), Some(input), cx);
        self._shell_task = Some(cx.spawn(async move |this, cx| {
            let ran = ran.await;
            let _ = this.update(cx, |this, cx| {
                let out = match ran {
                    Ok(out) if out.code == Some(0) => out.stdout,
                    Ok(out) => return this.set_message(out.failure(&command), cx),
                    Err(error) => {
                        return this.set_message(format!("Could not run {command}: {error}"), cx);
                    }
                };
                let said = editor.update(cx, |editor, cx| {
                    if editor.buf.version() != version {
                        return "The text changed while the command ran".to_string();
                    }
                    editor.replace_lines(first, last, &out, cx);
                    let lines = out.lines().count();
                    format!("{lines} line{} from {command}", plural(lines))
                });
                this.set_message(said, cx);
            });
        }));
    }

    /// `:r file` and `:r !command`: put the text of a file, or what a
    /// command prints, below a line of the file being edited: the last
    /// line of `range`, or the cursor's.
    fn read_into(&mut self, range: Option<(usize, usize)>, arg: String, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor().cloned() else {
            self.set_message("No file to read into", cx);
            return;
        };
        let (line, version) = editor.read_with(cx, |editor, _| {
            let buf = &editor.buf;
            let line = range.map_or(buf.line_of(editor.vim.cursor), |(_, last)| last);
            (line.min(buf.last_line()), buf.version())
        });
        let put = move |this: &mut Self, text: String, from: &str, cx: &mut Context<Self>| {
            let said = editor.update(cx, |editor, cx| {
                if editor.buf.version() != version {
                    return "The text changed while the command ran".to_string();
                }
                if text.is_empty() {
                    return format!("{from} has no text");
                }
                editor.insert_lines_below(line, &text, cx);
                let lines = text.lines().count();
                format!("{lines} line{} from {from}", plural(lines))
            });
            this.set_message(said, cx);
        };
        let Some(command) = arg.strip_prefix('!') else {
            if arg.is_empty() {
                self.set_message(
                    "Give :r a file, as :r notes.txt, or a command, as :r !date",
                    cx,
                );
                return;
            }
            let path = from_home(&arg);
            let path = match path.is_absolute() {
                true => path,
                false => self.root.join(path),
            };
            return match std::fs::read(&path) {
                Ok(bytes) => put(self, String::from_utf8_lossy(&bytes).into_owned(), &arg, cx),
                Err(error) => self.set_message(format!("{arg}: {error}"), cx),
            };
        };
        let command = command.trim().to_string();
        if command.is_empty() {
            self.set_message("Give :r ! a command to run, as :r !date", cx);
            return;
        }
        let ran = self.run_in_shell(command.clone(), None, cx);
        self._shell_task = Some(cx.spawn(async move |this, cx| {
            let ran = ran.await;
            let _ = this.update(cx, |this, cx| match ran {
                Ok(out) if out.code == Some(0) => put(this, out.stdout, &command, cx),
                Ok(out) => this.set_message(out.failure(&command), cx),
                Err(error) => this.set_message(format!("Could not run {command}: {error}"), cx),
            });
        }));
    }

    /// Run `command` as `:!` does, on a thread of its own, with `input`
    /// to read if it is given some. What it printed and what it said was
    /// wrong come apart.
    fn run_in_shell(
        &mut self,
        command: String,
        input: Option<String>,
        cx: &mut Context<Self>,
    ) -> Task<Result<ShellOutput, String>> {
        let env = self.env.clone();
        let root = self.root.clone();
        let (tx, rx) = futures::channel::oneshot::channel();
        // Not the executor's: the command, and the environment it waits
        // for, can take minutes.
        let spawned = std::thread::Builder::new().name("med-shell".into()).spawn({
            move || {
                let _ = tx.send(run_shell_apart(&env.wait(), &command, &root, input));
            }
        });
        cx.background_spawn(async move {
            spawned.map_err(|error| error.to_string())?;
            rx.await
                .unwrap_or_else(|_| Err("it stopped before it was done".into()))
        })
    }

    /// What `:!command` printed, in its tab if it is still open, and how
    /// it ended, in the status bar.
    fn shell_done(
        &mut self,
        command: &str,
        header: &str,
        ran: Result<(String, Option<i32>), String>,
        cx: &mut Context<Self>,
    ) {
        let (body, said) = match ran {
            Ok((mut out, code)) => {
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                let end = match code {
                    Some(code) => format!("exit {code}"),
                    None => "stopped by a signal".to_string(),
                };
                (format!("{out}[{end}]\n"), format!(":!{command}: {end}"))
            }
            Err(problem) => (format!("{problem}\n"), format!(":!{command}: {problem}")),
        };
        let found = self.find_tab(cx, |editor| {
            let scratch = editor.scratch.as_ref();
            scratch.is_some_and(|scratch| scratch.name == SHELL_OUTPUT)
        });
        if let Some((pane, tab)) = found
            && let Some(editor) = self.panes[pane].tabs[tab].editor().cloned()
        {
            let text = format!("{header}{body}");
            editor.update(cx, |editor, cx| editor.replace_text(&text, cx));
        }
        self.set_message(said, cx);
    }

    /// Without `command`, and unless `new`, to the terminal still running,
    /// out of normal mode, if there is one. Otherwise, a new one in `cwd`
    /// and the project's environment, running `command` if given rather
    /// than the shell: in a pane split off `split` way from the focused
    /// one, or as a tab of it for `None`. The terminal that has the keys,
    /// if one could be started.
    pub(crate) fn open_terminal(
        &mut self,
        command: Option<String>,
        cwd: PathBuf,
        new: bool,
        split: Option<Axis>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<TermView>> {
        if command.is_none() && !new {
            let running = self.find_item(|item| {
                item.terminal()
                    .is_some_and(|terminal| terminal.read(cx).is_running())
            });
            if let Some((pane, tab)) = running {
                // To the terminal itself, out of normal mode.
                self.terminal_insert(pane, tab, window, cx);
                return self.panes[pane].tabs[tab].terminal().cloned();
            }
        }
        // Not to be waited for here: direnv evaluating a flake can take
        // minutes.
        let env = match self.env.get() {
            Some(env) => env,
            None => {
                self.set_message(
                    "The project environment is still loading: this terminal has med's",
                    cx,
                );
                Arc::new(ProjectEnv::inherited())
            }
        };
        let vars: HashMap<String, String> = env
            .vars()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        let shell = vars.get("SHELL").cloned();
        let (program, args) = match &command {
            Some(command) => (
                Some(shell.unwrap_or_else(|| "/bin/sh".to_string())),
                vec!["-c".to_string(), command.clone()],
            ),
            None => (shell, Vec::new()),
        };
        let options = med_term::Options {
            program,
            args,
            cwd: Some(cwd),
            env: vars,
            // Sized when it is first drawn.
            cols: 80,
            rows: 24,
        };
        let (terminal, events) = match med_term::Terminal::spawn(options) {
            Ok(spawned) => spawned,
            Err(error) => {
                self.set_message(format!("Could not start a terminal: {error:#}"), cx);
                return None;
            }
        };
        let view = cx.new(|cx| TermView::new(terminal, events, command, cx));
        self._subscriptions
            .push(cx.subscribe_in(&view, window, Self::on_terminal_event));
        let item = Item::terminal_of(view.clone());
        match split {
            Some(axis) => self.split_with(axis, item, window, cx),
            None => {
                let index = self.place_tab(item, cx);
                self.activate(index, window, cx);
            }
        }
        Some(view)
    }

    /// The terminal a program knows by `id`, in any pane.
    pub(crate) fn terminal_by_id(&self, id: u64) -> Option<Entity<TermView>> {
        self.panes
            .iter()
            .flat_map(|pane| pane.tabs.iter().filter_map(Item::terminal))
            .find(|view| terminal_id(view) == id)
            .cloned()
    }

    /// Every terminal, from the top left pane, for `(terminals)`.
    pub(crate) fn terminal_infos(&self, cx: &App) -> Vec<TerminalInfo> {
        let order = self.layout.panes();
        order
            .iter()
            .filter_map(|id| self.pane_index(*id))
            .flat_map(|index| self.panes[index].tabs.iter().filter_map(Item::terminal))
            .map(|view| {
                let terminal = view.read(cx);
                TerminalInfo {
                    id: terminal_id(view),
                    title: terminal.title(),
                    command: terminal.command().map(str::to_string),
                    running: terminal.is_running(),
                    exit_code: terminal.exit_code(),
                }
            })
            .collect()
    }

    /// Close the tab of the terminal `id`, hanging up on its program.
    /// False if there is no such terminal.
    pub(crate) fn close_terminal(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let found = self.find_item(|item| item.terminal().is_some_and(|v| terminal_id(v) == id));
        let Some((pane, tab)) = found else {
            return false;
        };
        let other = (pane != self.focused).then(|| self.panes[self.focused].id);
        self.focused = pane;
        self.close_tab(tab, true, window, cx);
        // The keys stay where they were, if that pane is still there.
        if let Some(index) = other.and_then(|id| self.pane_index(id)) {
            self.focus_pane(index, window, cx);
        }
        true
    }

    /// Go to the tab of the panel `name` opened with `arg`, or open one,
    /// in the focused pane or, given `split`, in a pane split off from it.
    /// Given a title, the tab has it from now on. The tab's number.
    pub(crate) fn open_panel_tab(
        &mut self,
        name: SharedString,
        arg: med_lisp::Value,
        title: Option<SharedString>,
        split: Option<Axis>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> u64 {
        let found = self.find_item(|item| {
            item.panel().is_some_and(|view| {
                let view = view.read(cx);
                *view.name() == name && view.panel_tab().is_some_and(|tab| tab.arg == arg)
            })
        });
        let item = match found {
            Some((pane, tab)) => {
                let item = self.panes[pane].tabs[tab].clone();
                if let (Some(title), Some(view)) = (title, item.panel()) {
                    view.update(cx, |view, _| view.set_title(title));
                }
                if split.is_none() {
                    let index = self.bring_tab(pane, tab, window, cx);
                    self.activate(index, window, cx);
                    return item.panel().map_or(0, panel_tab_id);
                }
                self.take_tab(pane, tab, window, cx)
            }
            None => {
                let workspace = cx.weak_entity();
                let title = title.unwrap_or_else(|| name.clone());
                Item::Panel(cx.new(|cx| PanelView::tab(name, arg, title, workspace, cx)))
            }
        };
        let id = item.panel().map_or(0, panel_tab_id);
        match split {
            Some(axis) => self.split_with(axis, item, window, cx),
            None => {
                let index = self.place_tab(item, cx);
                self.activate(index, window, cx);
            }
        }
        id
    }

    /// Close the tab of a panel numbered `id`. False if there is no such
    /// tab.
    pub(crate) fn close_panel_tab(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let found = self.find_item(|item| item.panel().is_some_and(|v| panel_tab_id(v) == id));
        let Some((pane, tab)) = found else {
            return false;
        };
        let other = (pane != self.focused).then(|| self.panes[self.focused].id);
        self.focused = pane;
        self.close_tab(tab, true, window, cx);
        // The keys stay where they were, if that pane is still there.
        if let Some(index) = other.and_then(|id| self.pane_index(id)) {
            self.focus_pane(index, window, cx);
        }
        true
    }

    fn on_terminal_event(
        &mut self,
        terminal: &Entity<TermView>,
        event: &TermViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let item = Item::terminal_of(terminal.clone());
        match event {
            TermViewEvent::KeyPress => {
                self.message = None;
                if self.active_item() != Some(&item) {
                    self.follow(&item, window, cx);
                }
            }
            TermViewEvent::Normal => {
                if let Some((pane, tab)) = self.find_item(|tab| *tab == item) {
                    self.terminal_normal(pane, tab, window, cx);
                }
            }
            TermViewEvent::Close => {
                if let Some((pane, tab)) = self.find_item(|tab| *tab == item) {
                    self.focused = pane;
                    self.close_tab(tab, true, window, cx);
                }
            }
            TermViewEvent::Changed => {
                if self.active_item() == Some(&item) {
                    window.set_window_title(&self.title(cx));
                }
                cx.notify();
            }
            TermViewEvent::Exited(code) => {
                if self.active_item() == Some(&item) {
                    window.set_window_title(&self.title(cx));
                }
                cx.notify();
                let id = Value::from(terminal_id(terminal) as i64);
                let code = code.map_or(Value::Nil, |code| Value::from(code as i64));
                script::run_hook("terminal-exited", vec![id, code], window, cx);
            }
        }
    }

    /// The terminal of tab `tab` of pane `pane` to normal mode: the tab
    /// shows, and the keys go to, a copy of what went by, in an editor,
    /// its cursor where the terminal's is, or at the top of what was
    /// being looked at.
    fn terminal_normal(
        &mut self,
        pane: usize,
        tab: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.panes[pane].tabs[tab].terminal().cloned() else {
            return;
        };
        let history = view.read(cx).history();
        let editor = cx.new(|cx| {
            let mut editor = Editor::new(None, &history.text, None, cx);
            // Nowhere to be written, and never unsaved.
            editor.scratch = Some(Scratch {
                name: SharedString::from(view.read(cx).title()),
                on_save: None,
            });
            editor
        });
        self.watch(&editor, window, cx);
        editor.update(cx, |editor, cx| {
            editor.goto_line_col(history.line, history.col, cx)
        });
        if let Item::Terminal { normal, .. } = &mut self.panes[pane].tabs[tab] {
            *normal = Some(editor);
        }
        self.focused = pane;
        self.activate(tab, window, cx);
    }

    /// The terminal of tab `tab` of pane `pane`, out of normal mode if it
    /// was in it, gets the keys.
    fn terminal_insert(
        &mut self,
        pane: usize,
        tab: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Item::Terminal { normal, .. } = &mut self.panes[pane].tabs[tab] {
            *normal = None;
        }
        self.focused = pane;
        self.activate(tab, window, cx);
    }

    /// Out of a terminal: one that is a tab among others, as
    /// terminal-split nil opens it, to the tab shown before it; one with a
    /// pane of its own, to the pane before.
    fn leave_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs().len() > 1 {
            let pane = self.pane();
            let alternate = pane
                .alternate
                .as_ref()
                .and_then(|alternate| pane.tabs.iter().position(|tab| tab == alternate));
            match alternate {
                Some(index) => self.activate(index, window, cx),
                None => self.cycle_tab(-1, window, cx),
            }
        } else if self.panes.len() > 1 {
            self.cycle_pane(-1, window, cx);
        } else {
            self.set_message("There is nowhere else to go: :vsplit, or :e a file", cx);
        }
    }

    /// A file or directory was moved from `from` to `to`: the tabs that
    /// had it, or something in it, have the new path.
    pub(crate) fn renamed(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) {
        for tab in self.all_editors().cloned().collect::<Vec<_>>() {
            let moved = tab.read(cx).path.as_deref().and_then(|path| {
                let rest = path.strip_prefix(from).ok()?;
                Some(match rest.as_os_str().is_empty() {
                    true => to.to_path_buf(),
                    false => to.join(rest),
                })
            });
            if let Some(path) = moved {
                tab.update(cx, |editor, cx| editor.set_path(path, cx));
            }
        }
        for (path, _) in &mut self.jumps {
            if let Ok(rest) = path.strip_prefix(from) {
                *path = match rest.as_os_str().is_empty() {
                    true => to.to_path_buf(),
                    false => to.join(rest),
                };
            }
        }
        cx.notify();
    }

    /// An unnamed, empty tab, so that with no file open the keys still
    /// have an editor to go to (`:e`, the leader keys…).
    fn open_empty(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Watched once, by `empty_editor`: `add_tab` would watch it again,
        // and every command it asks for would run twice.
        let editor = self.empty_editor(window, cx);
        let index = self.place_tab(Item::Editor(editor), cx);
        self.activate(index, window, cx);
    }

    /// The editor of an unnamed, empty tab, not yet in a pane.
    fn empty_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<Editor> {
        let lsp = self.lsp.clone();
        let editor = cx.new(|cx| Editor::new(None, "", Some(lsp), cx));
        self.watch(&editor, window, cx);
        editor
    }

    /// Hear what a new editor has to say.
    fn watch(&mut self, editor: &Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.root.clone();
        editor.update(cx, |editor, _| editor.root = Some(root));
        self._subscriptions
            .push(cx.subscribe_in(editor, window, Self::on_editor_event));
    }

    fn add_tab(&mut self, editor: Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) {
        self.watch(&editor, window, cx);
        let index = self.place_tab(Item::Editor(editor), cx);
        self.activate(index, window, cx);
    }

    /// Put a tab in the focused pane, after the one shown, and say where.
    fn place_tab(&mut self, item: Item, cx: &App) -> usize {
        // The empty tab there for want of a file gives way to the first
        // thing opened, as in vim.
        let pristine = self
            .active_editor()
            .is_some_and(|tab| tab.read(cx).is_pristine());
        let pane = self.pane_mut();
        if pristine {
            pane.tabs[pane.active] = item;
            return pane.active;
        }
        let index = (pane.active + 1).min(pane.tabs.len());
        pane.tabs.insert(index, item);
        index
    }

    /// The tab `tab` of the pane `pane`, in the focused pane: where it is
    /// if it is there, or else brought over from the other, which shows
    /// the tab before it, or an empty one if that was its only one.
    /// Not shown yet.
    fn bring_tab(
        &mut self,
        pane: usize,
        tab: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        if pane == self.focused {
            return tab;
        }
        let item = self.take_tab(pane, tab, window, cx);
        self.place_tab(item, cx)
    }

    /// Take the tab `tab` out of the pane `pane`, which shows the tab
    /// before it, or an empty one if that was its only one.
    fn take_tab(
        &mut self,
        pane: usize,
        tab: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Item {
        let other = &mut self.panes[pane];
        let item = other.tabs.remove(tab);
        if tab < other.active || other.active >= other.tabs.len() {
            other.active = other.active.saturating_sub(1);
        }
        if other.tabs.is_empty() {
            let empty = self.empty_editor(window, cx);
            self.panes[pane].tabs.push(Item::Editor(empty));
        }
        item
    }

    // ---- session -------------------------------------------------------

    /// What is open, as it would be restored: the panes as they are split,
    /// each with its files and where the cursor is in them. `None` if no
    /// file is open.
    pub(crate) fn session(&self, cx: &App) -> Option<Session> {
        let layout = self.saved_layout(&self.layout, cx)?;
        // A tab that is no file is left out like a file that went.
        let layout = session::prune(layout, &|tab| !tab.path.as_os_str().is_empty())?;
        Some(Session::new(layout))
    }

    fn saved_layout(&self, layout: &Layout, cx: &App) -> Option<Saved> {
        match layout {
            Layout::Pane(id) => {
                let index = self.pane_index(*id)?;
                let pane = &self.panes[index];
                let tabs = pane.tabs.iter().map(|item| {
                    // A terminal's copy in normal mode is an editor, but no
                    // file's.
                    let file = match item {
                        Item::Editor(editor) => {
                            let editor = editor.read(cx);
                            editor
                                .path
                                .clone()
                                .filter(|_| editor.scratch.is_none())
                                .map(|path| (path, editor.cursor_position()))
                        }
                        // Kept in its place, so that the tab shown is.
                        Item::Terminal { .. } | Item::Panel(_) => None,
                    };
                    let (path, (line, col)) = file.unwrap_or_default();
                    SavedTab {
                        path,
                        line: line.saturating_sub(1),
                        col: col.saturating_sub(1),
                    }
                });
                Some(Saved::Pane(SavedPane {
                    tabs: tabs.collect(),
                    active: pane.active,
                    focused: index == self.focused,
                }))
            }
            // Sizes are not kept: a session's panes come back even.
            Layout::Split(axis, parts, _) => {
                let parts = parts.iter().filter_map(|part| self.saved_layout(part, cx));
                Some(Saved::Split((*axis).into(), parts.collect()))
            }
        }
    }

    /// What to keep on quitting, and where: `None` if this workspace keeps
    /// no session. Taken before the last tab closes, as `:q` closes it.
    fn session_on_quit(&self, cx: &App) -> Option<(PathBuf, Option<Session>)> {
        if !self.keeps_session {
            return None;
        }
        let dir = cx.global::<crate::Settings>().session_dir.clone()?;
        Some((dir, self.session(cx)))
    }

    /// Keep what [`Self::session_on_quit`] took, once: whatever closes on
    /// the way out (the window, after `:q`) is not to write over it. There
    /// is no status bar to say what went wrong by now.
    /// Quitting: the unsaved changes there are, `!` let go, and what was
    /// kept of them is taken away, or it would come back.
    pub(crate) fn let_unsaved_go(&mut self, cx: &mut Context<Self>) {
        self.closing = true;
        for editor in self.all_editors().cloned().collect::<Vec<_>>() {
            editor.update(cx, |editor, cx| editor.drop_unsaved(cx));
        }
    }

    /// After anything: if the tabs, the panes or which are shown are not
    /// as the session was last kept, keep it again once they have stayed
    /// so for a moment. Where the cursors are is kept then too, but their
    /// moving does not keep it.
    fn session_may_have_changed(&mut self, cx: &mut Context<Self>) {
        if !self.keeps_session || cx.global::<crate::Settings>().session_dir.is_none() {
            return;
        }
        let shape = self.session(cx).map(|session| session.shape());
        if shape == self.session_shape {
            return;
        }
        self.session_shape = shape;
        self._session_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SESSION_DELAY).await;
            this.update(cx, |this, cx| {
                this._session_task = None;
                // Quitting kept it last.
                if !this.keeps_session {
                    return;
                }
                let Some(dir) = cx.global::<crate::Settings>().session_dir.clone() else {
                    return;
                };
                let session = this.session(cx);
                this.session_shape = session.as_ref().map(Session::shape);
                if let Err(error) = session::write(&dir, &this.root, session.as_ref()) {
                    this.set_message(format!("Could not keep the session: {error}"), cx);
                }
            })
            .ok();
        }));
    }

    fn keep_session(&mut self, kept: Option<(PathBuf, Option<Session>)>) {
        let Some((dir, session)) = kept else {
            return;
        };
        self.keeps_session = false;
        if let Err(error) = session::write(&dir, &self.root, session.as_ref()) {
            eprintln!("med: could not keep the session: {error}");
        }
    }

    /// Keep what is open as the project's session now, as `:mksession`.
    fn write_session(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = cx.global::<crate::Settings>().session_dir.clone() else {
            self.set_message("Sessions are off (--no-session or MED_NO_SESSION)", cx);
            return;
        };
        let session = self.session(cx);
        let message = match session::write(&dir, &self.root, session.as_ref()) {
            Ok(()) if session.is_none() => "No file is open: the session is forgotten".to_string(),
            Ok(()) => format!(
                "Session written to {}",
                session::file(&dir, &self.root).display()
            ),
            Err(error) => format!("Could not write the session: {error}"),
        };
        self.set_message(message, cx);
    }

    /// The unsaved changes that meds which stopped left of the project's
    /// files, but for those a tab of this med took up. `me` is this
    /// workspace, which may be being updated.
    pub(crate) fn left_unsaved(&self, me: EntityId, cx: &App) -> Vec<crate::recovery::Left> {
        let settings = cx.global::<crate::Settings>();
        let Some(dir) = settings.recovery_dir.clone().filter(|_| settings.recovery) else {
            return Vec::new();
        };
        let mut taken = HashSet::new();
        let mut take = |workspace: &Workspace| {
            for editor in workspace.all_editors() {
                let editor = editor.read(cx);
                if let Some(path) = editor.path.clone().filter(|_| editor.keeps_unsaved()) {
                    taken.insert(path);
                }
            }
        };
        take(self);
        let others = cx.try_global::<Workspaces>().map(|all| all.0.as_slice());
        for (_, workspace) in others.unwrap_or_default() {
            if workspace.entity_id() != me
                && let Some(workspace) = workspace.upgrade()
            {
                take(workspace.read(cx));
            }
        }
        let mut left = crate::recovery::left(&dir, &self.root);
        left.retain(|left| !taken.contains(&left.path));
        left
    }

    /// On opening, how many files not open have unsaved changes kept.
    fn left_unsaved_said(&self, me: EntityId, cx: &App) -> Option<String> {
        let open: HashSet<PathBuf> = self
            .all_editors()
            .filter_map(|editor| editor.read(cx).path.clone())
            .collect();
        let mut left = self.left_unsaved(me, cx);
        left.retain(|left| !open.contains(&left.path));
        match left.len() {
            0 => None,
            1 => Some(format!(
                "{} has unsaved changes kept from before: :workspace.recover_list",
                self.relative(&left[0].path)
            )),
            count => Some(format!(
                "{count} files have unsaved changes kept from before: :workspace.recover_list"
            )),
        }
    }

    /// `:workspace.recover_list`: the files with unsaved changes kept,
    /// for a program to list; or the first of them opened.
    fn recover_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let left = self.left_unsaved(cx.entity_id(), cx);
        let Some(first) = left.first() else {
            self.set_message("No unsaved changes are kept for the project's files", cx);
            return;
        };
        let list = Value::list(left.iter().map(|left| {
            let when = crate::recovery::when(left.written);
            let label = match left.stale {
                false => format!("unsaved changes from {when}"),
                true => format!("unsaved changes from {when}, the file changed since"),
            };
            crate::host::location(&self.root, left.path.clone(), left.line, 0, Some(label))
        }));
        if script::run_hook("locations", vec![list], window, cx) {
            return;
        }
        let (path, line, count) = (first.path.clone(), first.line, left.len());
        let at = lsp::Position::new(line as u32, 0);
        self.open_location(&path, at, window, cx);
        if count > 1 {
            self.set_message(
                format!("The first of {count} files with unsaved changes kept"),
                cx,
            );
        }
    }

    /// Open what the project's session has, in its panes, in place of the
    /// one empty pane there is so far. Whether there was anything to open,
    /// and what was wrong with the session if it could not be read. Files
    /// no longer there are left out, and the panes left with none.
    fn restore_session(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (bool, Option<String>) {
        let Some(dir) = cx.global::<crate::Settings>().session_dir.clone() else {
            return (false, None);
        };
        let session = match session::read(&dir, &self.root) {
            Ok(Some(session)) => session,
            Ok(None) => return (false, None),
            Err(error) => return (false, Some(format!("Session not restored: {error}"))),
        };
        // A file has one buffer: the first pane to have it keeps it.
        let seen = RefCell::new(HashSet::new());
        let keep =
            |tab: &SavedTab| tab.path.is_file() && seen.borrow_mut().insert(tab.path.clone());
        let Some(saved) = session::prune(session.layout, &keep) else {
            return (false, None);
        };
        let mut panes = Vec::new();
        let mut focused = 0;
        let layout = self.rebuild(saved, &mut panes, &mut focused, window, cx);
        // Every file could have failed to read after all.
        let Some(layout) = layout else {
            return (false, None);
        };
        self.panes = panes;
        self.layout = layout;
        self.focused = focused;
        let active = self.pane().active;
        self.activate(active, window, cx);
        (true, None)
    }

    /// The panes of `saved`, read into `panes`, and how they are laid out.
    fn rebuild(
        &mut self,
        saved: Saved,
        panes: &mut Vec<Pane>,
        focused: &mut usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Layout> {
        match saved {
            Saved::Pane(pane) => {
                let mut tabs = Vec::new();
                let mut active = 0;
                for (index, tab) in pane.tabs.into_iter().enumerate() {
                    let Some(editor) = self.read_file(tab.path, cx) else {
                        continue;
                    };
                    self.watch(&editor, window, cx);
                    // With its unsaved changes back, where the cursor was
                    // then: the session is not kept as the cursor moves.
                    if !editor.read(cx).keeps_unsaved() {
                        editor.update(cx, |editor, cx| editor.goto_line_col(tab.line, tab.col, cx));
                    }
                    if index <= pane.active {
                        active = tabs.len();
                    }
                    tabs.push(Item::Editor(editor));
                }
                if tabs.is_empty() {
                    return None;
                }
                let id = self.next_pane;
                self.next_pane += 1;
                if pane.focused {
                    *focused = panes.len();
                }
                panes.push(Pane::new(id, tabs, active));
                Some(Layout::Pane(id))
            }
            Saved::Split(axis, parts) => {
                let mut built: Vec<Layout> = parts
                    .into_iter()
                    .filter_map(|part| self.rebuild(part, panes, focused, window, cx))
                    .collect();
                match built.len() {
                    0 => None,
                    1 => built.pop(),
                    _ => Some(Layout::even(axis.into(), built)),
                }
            }
        }
    }

    // ---- panes ---------------------------------------------------------

    /// Give the keys to the pane `pane`, and show its tab.
    fn focus_pane(&mut self, pane: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.focused = pane;
        let active = self.pane().active;
        self.activate(active, window, cx);
    }

    /// Split the focused pane: a new one with an empty tab goes right
    /// of it, or below it, and has the keys.
    fn split(&mut self, axis: Axis, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.empty_editor(window, cx);
        self.split_with(axis, Item::Editor(editor), window, cx);
    }

    /// Split the focused pane, the new one having `item`, which has been
    /// watched, and the keys.
    fn split_with(&mut self, axis: Axis, item: Item, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.next_pane;
        self.next_pane += 1;
        self.layout.split(self.pane().id, axis, id);
        self.panes.push(Pane::new(id, vec![item], 0));
        self.focus_pane(self.panes.len() - 1, window, cx);
    }

    /// The pane `direction` of the focused one gets the keys, if there is
    /// one there.
    fn focus_toward(&mut self, direction: Direction, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.layout.neighbor(self.pane().id, direction);
        if let Some(pane) = next.and_then(|id| self.pane_index(id)) {
            self.focus_pane(pane, window, cx);
        }
    }

    /// The next pane, from the top left round, gets the keys; or the one
    /// before.
    fn cycle_pane(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let order = self.layout.panes();
        let at = order
            .iter()
            .position(|id| *id == self.pane().id)
            .unwrap_or(0);
        let next = (at as isize + delta).rem_euclid(order.len() as isize) as usize;
        if let Some(pane) = self.pane_index(order[next]) {
            self.focus_pane(pane, window, cx);
        }
    }

    /// Take the focused pane away. Its tabs go with the keys to the pane
    /// before it, or after it if it was the first: nothing is closed.
    fn close_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panes.len() == 1 {
            self.set_message("The last pane stays: :q closes its tab", cx);
            return;
        }
        let id = self.pane().id;
        let order = self.layout.panes();
        let at = order.iter().position(|pane| *pane == id).unwrap_or(0);
        let next = if at > 0 { order[at - 1] } else { order[1] };
        self.layout.remove(id);
        let gone = self.panes.remove(self.focused);
        self.focused = self.pane_index(next).unwrap_or(0);
        self.adopt(gone.tabs, cx);
        let active = self.pane().active;
        self.activate(active, window, cx);
    }

    /// The tab shown goes to the pane `direction` of the focused one, and
    /// the keys with it; with no pane that way, to a new one split off
    /// there. A pane left with no tab is closed.
    fn move_tab(&mut self, direction: Direction, window: &mut Window, cx: &mut Context<Self>) {
        let from = self.pane().id;
        let alone = self.tabs().len() == 1;
        let to = self.layout.neighbor(from, direction);
        if to.is_none() && alone {
            self.set_message("There is no pane that way to move the tab to", cx);
            return;
        }
        let item = if alone {
            // The pane goes with its tab: the keys follow the tab.
            self.layout.remove(from);
            let mut gone = self.panes.remove(self.focused);
            gone.tabs.remove(0)
        } else {
            let active = self.pane().active;
            self.take_tab(self.focused, active, window, cx)
        };
        match to.and_then(|to| self.pane_index(to)) {
            Some(pane) => {
                self.focused = pane;
                let index = self.place_tab(item, cx);
                self.activate(index, window, cx);
            }
            None => {
                let (axis, after) = match direction {
                    Direction::Left => (Axis::Row, false),
                    Direction::Right => (Axis::Row, true),
                    Direction::Up => (Axis::Column, false),
                    Direction::Down => (Axis::Column, true),
                };
                let id = self.next_pane;
                self.next_pane += 1;
                self.layout.insert(from, axis, id, after);
                self.panes.push(Pane::new(id, vec![item], 0));
                self.focus_pane(self.panes.len() - 1, window, cx);
            }
        }
    }

    /// The focused pane changes places with the pane or split after it,
    /// or before it if it is the last; the keys stay with it.
    fn exchange_pane(&mut self, cx: &mut Context<Self>) {
        if !self.layout.exchange(self.pane().id) {
            self.set_message("There is no other pane to exchange with", cx);
        }
        cx.notify();
    }

    /// The panes and splits beside the focused one, and it, each one
    /// place on, the last coming round to the first; or back. The keys
    /// stay with the pane.
    fn rotate_panes(&mut self, forward: bool, cx: &mut Context<Self>) {
        if !self.layout.rotate(self.pane().id, forward) {
            self.set_message("There is no other pane to rotate", cx);
        }
        cx.notify();
    }

    /// The focused pane `steps` twentieths of its split taller, or wider,
    /// from the pane beside it; smaller for fewer than 0.
    fn resize_pane(&mut self, axis: Axis, steps: isize, cx: &mut Context<Self>) {
        let share = steps as f32 * RESIZE_STEP;
        if !self.layout.resize(self.pane().id, axis, share) {
            let way = match axis {
                Axis::Row => "beside",
                Axis::Column => "above or below",
            };
            self.set_message(
                format!("There is no pane {way} this one to take room from"),
                cx,
            );
        }
        cx.notify();
    }

    /// Only the focused pane: the others' tabs come into it.
    fn only_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.pane().id;
        let order = self.layout.panes();
        let mut others: Vec<Pane> = Vec::new();
        for pane in std::mem::take(&mut self.panes) {
            if pane.id == id {
                self.panes.push(pane);
            } else {
                others.push(pane);
            }
        }
        others.sort_by_key(|pane| order.iter().position(|id| *id == pane.id));
        self.focused = 0;
        self.layout = Layout::Pane(id);
        for pane in others {
            self.adopt(pane.tabs, cx);
        }
        let active = self.pane().active;
        self.activate(active, window, cx);
    }

    /// Tabs of a pane that is gone, at the end of the focused pane's; its
    /// empty tabs are dropped.
    fn adopt(&mut self, tabs: Vec<Item>, cx: &App) {
        let kept = tabs.into_iter().filter(|tab| !tab.is_pristine(cx));
        self.pane_mut().tabs.extend(kept);
    }

    /// A tab of another pane had a key: that pane has the keys now.
    fn follow(&mut self, item: &Item, window: &mut Window, cx: &mut Context<Self>) {
        let found = self.panes.iter().enumerate().find_map(|(pane, at)| {
            let tab = at.tabs.iter().position(|tab| tab == item)?;
            Some((pane, tab))
        });
        if let Some((pane, tab)) = found {
            self.focused = pane;
            self.activate(tab, window, cx);
        }
    }

    /// The tab, in any pane, that has `path`.
    #[cfg(test)]
    pub(crate) fn find_editor(&self, path: &Path, cx: &App) -> Option<Entity<Editor>> {
        let (pane, tab) = self.find_tab(cx, |editor| editor.path.as_deref() == Some(path))?;
        self.panes[pane].tabs[tab].editor().cloned()
    }

    /// The panes, from the top left, each as what it shows, for `(panes)`.
    /// How the panes are split, and how big each part is.
    #[cfg(test)]
    pub(crate) fn layout(&self) -> &Layout {
        &self.layout
    }

    pub(crate) fn pane_infos(&self, cx: &App) -> Vec<PaneInfo> {
        let order = self.layout.panes();
        order
            .iter()
            .filter_map(|id| self.pane_index(*id))
            .map(|index| {
                let pane = &self.panes[index];
                let item = pane.tabs.get(pane.active);
                // A file or a program's text: not a terminal's copy.
                let editor = match item {
                    Some(Item::Editor(editor)) => Some(editor.read(cx)),
                    _ => None,
                };
                PaneInfo {
                    focused: index == self.focused,
                    scratch: editor.and_then(|e| e.scratch.as_ref().map(|s| s.name.clone())),
                    path: editor.and_then(|e| e.path.clone()),
                    terminal: item.and_then(Item::terminal).map(terminal_id),
                    panel: item.and_then(Item::panel).map(panel_tab_id),
                }
            })
            .collect()
    }

    /// Every tab of every pane, from the top left: `(tabs)`.
    pub(crate) fn tab_infos(&self, cx: &App) -> Vec<TabInfo> {
        let order = self.layout.panes();
        let panes = order.iter().filter_map(|id| self.pane_index(*id));
        let mut infos = Vec::new();
        let mut stamps = Vec::new();
        for (nth, index) in panes.enumerate() {
            let pane = &self.panes[index];
            for (tab, item) in pane.tabs.iter().enumerate() {
                // A file or a program's text: not a terminal's copy.
                let editor = match item {
                    Item::Editor(editor) => Some(editor.read(cx)),
                    _ => None,
                };
                let path = editor.and_then(|e| e.path.clone());
                let shown = tab == pane.active;
                stamps.push(self.used.get(&item.id()).copied().unwrap_or(0));
                infos.push(TabInfo {
                    pane: nth,
                    tab,
                    shown,
                    focused: shown && index == self.focused,
                    file: path.as_deref().map(|path| self.relative(path)),
                    path,
                    scratch: editor.and_then(|e| e.scratch.as_ref().map(|s| s.name.clone())),
                    terminal: item.terminal().map(terminal_id),
                    panel: item.panel().map(panel_tab_id),
                    title: item.title(cx),
                    modified: editor.is_some_and(Editor::is_dirty),
                    used: 0,
                });
            }
        }
        // The last used first; those never used after, as they are.
        let mut by_use: Vec<usize> = (0..infos.len()).collect();
        by_use.sort_by_key(|at| std::cmp::Reverse(stamps[*at]));
        for (used, at) in by_use.into_iter().enumerate() {
            infos[at].used = used;
        }
        infos
    }

    /// Show the tab `tab` of the `nth` pane from the top left, both from
    /// 0, and give it the keys: `(show-tab)`. False if there is none.
    pub(crate) fn show_tab(
        &mut self,
        nth: usize,
        tab: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let pane = self.layout.panes().get(nth).copied();
        let Some(pane) = pane.and_then(|id| self.pane_index(id)) else {
            return false;
        };
        if tab >= self.panes[pane].tabs.len() {
            return false;
        }
        self.focused = pane;
        self.activate(tab, window, cx);
        true
    }

    /// The tab being edited, if it is a panel's: `(panel-tab)`.
    pub(crate) fn active_panel_tab(&self, cx: &App) -> Option<PanelTabInfo> {
        PanelTabInfo::of(self.active_item()?.panel()?, cx)
    }

    /// Every tab of a panel, in every pane from the top left.
    pub(crate) fn panel_tabs(&self, cx: &App) -> Vec<PanelTabInfo> {
        self.layout
            .panes()
            .iter()
            .filter_map(|id| self.pane_index(*id))
            .flat_map(|index| self.panes[index].tabs.iter())
            .filter_map(|item| PanelTabInfo::of(item.panel()?, cx))
            .collect()
    }

    /// The view of the panel's tab numbered `id`.
    pub(crate) fn panel_tab_view(&self, id: u64) -> Option<Entity<PanelView>> {
        let (pane, tab) =
            self.find_item(|item| item.panel().is_some_and(|v| panel_tab_id(v) == id))?;
        self.panes[pane].tabs[tab].panel().cloned()
    }

    /// Call the panel's tab numbered `id` `title`, or after its panel for
    /// `None`. False if there is no such tab.
    pub(crate) fn set_panel_tab_title(
        &mut self,
        id: u64,
        title: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.panel_tab_view(id) else {
            return false;
        };
        view.update(cx, |view, _| {
            let title = title.unwrap_or_else(|| view.name().clone());
            view.set_title(title);
        });
        window.set_window_title(&self.title(cx));
        cx.notify();
        true
    }

    /// Every tab of text `open-scratch` made, in every pane from the top
    /// left: its name, whether it has changes not written, and its text.
    pub(crate) fn scratch_tabs(&self, cx: &App) -> Vec<(SharedString, bool, String)> {
        let order = self.layout.panes();
        order
            .iter()
            .filter_map(|id| self.pane_index(*id))
            .flat_map(|index| self.panes[index].tabs.iter())
            .filter_map(|item| match item {
                Item::Editor(editor) => Some(editor.read(cx)),
                Item::Terminal { .. } | Item::Panel(_) => None,
            })
            .filter_map(|editor| {
                let scratch = editor.scratch.as_ref()?;
                Some((scratch.name.clone(), editor.is_dirty(), editor.buf.text()))
            })
            .collect()
    }

    /// Make the `nth` pane from the top left the focused one, for a
    /// program to work in, without giving it the keys: `(with-pane)`.
    /// What to give to [`Workspace::leave_pane`] after, or `None` if
    /// there is no such pane.
    pub(crate) fn enter_pane(&mut self, nth: usize, window: &Window, cx: &App) -> Option<LeftPane> {
        let id = *self.layout.panes().get(nth)?;
        let pane = self.pane_index(id)?;
        let left = LeftPane {
            id: self.pane().id,
            focus: window.focused(cx),
        };
        self.focused = pane;
        self.entered += 1;
        Some(left)
    }

    /// Back to the pane that was focused before [`Workspace::enter_pane`],
    /// the keyboard going back to what had it, which the function may
    /// have moved.
    pub(crate) fn leave_pane(
        &mut self,
        left: LeftPane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(pane) = self.pane_index(left.id) {
            self.focused = pane;
        }
        match left.focus {
            Some(handle) => handle.focus(window, cx),
            None => self.focus_handle.focus(window, cx),
        }
        window.set_window_title(&self.title(cx));
        self.entered = self.entered.saturating_sub(1);
        self.editor_changed(window, cx);
        cx.notify();
    }

    fn close_tab(
        &mut self,
        index: usize,
        force: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(item) = self.tabs().get(index).cloned() else {
            return true;
        };
        if !force && item.is_dirty(cx) {
            self.set_message("No write since last change (add ! to override)", cx);
            return false;
        }
        self.close_item(&item, window, cx);
        let pane = self.pane_mut();
        pane.tabs.remove(index);
        if pane.tabs.is_empty() {
            pane.active = 0;
            // A pane goes with its last tab, unless it is the only one.
            if self.panes.len() > 1 {
                self.close_pane(window, cx);
            } else {
                self.open_empty(window, cx);
            }
            return true;
        }
        let next = if index < pane.active || pane.active >= pane.tabs.len() {
            pane.active.saturating_sub(1)
        } else {
            pane.active
        };
        self.activate(next, window, cx);
        true
    }

    fn cycle_tab(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.pane();
        let count = pane.tabs.len() as isize;
        if count > 0 {
            let index = (pane.active as isize + delta).rem_euclid(count) as usize;
            self.activate(index, window, cx);
        }
    }

    /// Back to the tab the focused pane showed before this one, as vim's
    /// `ctrl-^`.
    fn alternate_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.pane();
        let index = pane
            .alternate
            .as_ref()
            .and_then(|alternate| pane.tabs.iter().position(|tab| tab == alternate));
        match index {
            Some(index) => self.activate(index, window, cx),
            None => self.set_message("No alternate tab", cx),
        }
    }

    /// A tab is going, out of its pane: a panel's tells the programs that
    /// asked, so that they can let go of what they kept for it.
    fn close_item(&mut self, item: &Item, window: &Window, cx: &mut Context<Self>) {
        if let Item::Editor(editor) = item {
            self.note_places(editor, cx);
        }
        item.close(cx);
        self.used.remove(&item.id());
        if let Some(tab) = item.panel().and_then(|view| PanelTabInfo::of(view, cx)) {
            let args = vec![
                med_lisp::Value::from(tab.id as i64),
                med_lisp::Value::from(tab.name.as_ref()),
                tab.arg,
            ];
            script::run_hook(script::PANEL_TAB_CLOSED, args, window, cx);
        }
    }

    /// Close every tab of the focused pane but the one shown. Unless
    /// `force`, the ones with unsaved changes stay.
    fn close_other_tabs(&mut self, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.pane();
        let Some(shown) = pane.tabs.get(pane.active).cloned() else {
            return;
        };
        let (kept, closed): (Vec<Item>, Vec<Item>) = pane
            .tabs
            .iter()
            .cloned()
            .partition(|tab| *tab == shown || (!force && tab.is_dirty(cx)));
        for tab in &closed {
            self.close_item(tab, window, cx);
        }
        let unsaved = kept.len() - 1;
        let index = kept.iter().position(|tab| *tab == shown).unwrap_or(0);
        self.pane_mut().tabs = kept;
        self.activate(index, window, cx);
        if unsaved > 0 {
            self.set_message(
                format!("{unsaved} tab(s) with unsaved changes stay (add ! to override)"),
                cx,
            );
        }
    }

    /// Whether closing the focused tab leaves nothing: the last tab of the
    /// last pane.
    fn last_tab(&self) -> bool {
        self.panes.len() == 1 && self.tabs().len() <= 1
    }

    fn save_active(&mut self, args: &Args, window: &Window, cx: &mut Context<Self>) -> bool {
        if let Some(panel @ Item::Panel(_)) = self.active_item() {
            let message = format!(
                "{} is a panel's tab, with nothing to be written",
                panel.title(cx)
            );
            self.set_message(message, cx);
            return false;
        }
        let Some(editor) = self.active_editor().cloned() else {
            return false;
        };
        // A program's text goes to the program, which says how it went.
        if let Some(scratch) = &editor.read(cx).scratch {
            let Some(on_save) = scratch.on_save.clone() else {
                let message = format!("{} is no file, and has nowhere to be written", scratch.name);
                self.set_message(message, cx);
                return false;
            };
            // The text as it is now: by the time the program runs, `:wq`
            // has closed the tab. Unsaved until the program gives the tab
            // its text again.
            let text = editor.read(cx).buf.text();
            script::write_scratch(on_save, text, args.clone(), window, cx);
            return true;
        }
        match editor.update(cx, |editor, cx| editor.save(args.bang, cx)) {
            Ok(()) => {
                let editor = editor.read(cx);
                let name = editor
                    .path
                    .as_deref()
                    .map(|p| self.relative(p))
                    .unwrap_or_default();
                let lines = editor.buf.line_count();
                self.set_message(format!("\"{name}\" {lines}L written"), cx);
                self.files_changed(window, cx);
                true
            }
            Err(error) => {
                self.set_message(format!("{error:#}"), cx);
                false
            }
        }
    }

    /// `(save-files)`: write every file of the window with unsaved
    /// changes, as they are ([`Editor::save_as_is`]), saying nothing. A
    /// file in the middle of an insert, changed on disk since it was read,
    /// or that cannot be written is left as it is. The files written:
    /// none once the window is closing with its changes let go.
    pub(crate) fn save_files(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<PathBuf> {
        if self.closing {
            return Vec::new();
        }
        let mut seen = HashSet::new();
        let editors: Vec<Entity<Editor>> = self
            .all_editors()
            .filter(|editor| seen.insert(editor.entity_id()))
            .cloned()
            .collect();
        let mut written = Vec::new();
        for editor in editors {
            let read = editor.read(cx);
            let saves = read.path.is_some()
                && read.scratch.is_none()
                && read.preview.is_none()
                && read.buf.is_dirty()
                && !read.buf.in_step();
            if saves
                && editor
                    .update(cx, |editor, cx| editor.save_as_is(cx))
                    .is_ok()
            {
                written.extend(editor.read(cx).path.clone());
            }
        }
        if !written.is_empty() {
            self.files_changed(window, cx);
        }
        written
    }

    /// `:e!`: the focused file as it is on disk, its unsaved changes
    /// dropped.
    fn reload_active(&mut self, cx: &mut Context<Self>) {
        let editor = match self.active_item() {
            Some(Item::Panel(_)) => None,
            _ => self.active_editor().cloned(),
        };
        let Some(editor) = editor.filter(|e| {
            let e = e.read(cx);
            e.path.is_some() && e.scratch.is_none()
        }) else {
            self.set_message("No file name", cx);
            return;
        };
        let message = match editor.update(cx, |editor, cx| editor.reload(cx)) {
            Ok(()) => {
                let editor = editor.read(cx);
                let name = editor
                    .path
                    .as_deref()
                    .map(|p| self.relative(p))
                    .unwrap_or_default();
                format!("\"{name}\" {}L read", editor.buf.line_count())
            }
            Err(error) => format!("{error:#}"),
        };
        self.set_message(message, cx);
    }

    // ---- jump list -----------------------------------------------------

    fn push_jump(&mut self, path: PathBuf, offset: usize) {
        self.jumps.truncate(self.jump_index);
        if self.jumps.last() != Some(&(path.clone(), offset)) {
            self.jumps.push((path, offset));
        }
        if self.jumps.len() > 100 {
            self.jumps.remove(0);
        }
        self.jump_index = self.jumps.len();
    }

    fn jump(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.active_editor().and_then(|editor| {
            let editor = editor.read(cx);
            Some((editor.path.clone()?, editor.vim.cursor))
        });
        let target = if back {
            if self.jump_index == 0 {
                return;
            }
            // Leaving the newest position: remember it so ctrl-i can return.
            if self.jump_index == self.jumps.len()
                && let Some(here) = here
            {
                self.jumps.push(here);
            }
            self.jump_index -= 1;
            self.jumps[self.jump_index].clone()
        } else {
            if self.jump_index + 1 >= self.jumps.len() {
                return;
            }
            self.jump_index += 1;
            self.jumps[self.jump_index].clone()
        };
        if let Some(editor) = self.open_path(&target.0, window, cx) {
            editor.update(cx, |editor, cx| editor.goto_offset(target.1, cx));
        }
    }

    // ---- lists of places -----------------------------------------------

    /// Keep `items` as a list of places, called `title`, to go through:
    /// a new one, or if `replace` in the place of the list in use when
    /// that has the same title. The files that are open keep their
    /// places where the text goes; the others are given theirs when they
    /// are opened. How many places it has.
    pub(crate) fn keep_places(
        &mut self,
        title: &str,
        mut items: Vec<PlaceItem>,
        replace: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> usize {
        // As the path of an open file is.
        for item in &mut items {
            if let Ok(path) = item.path.canonicalize() {
                item.path = path;
            }
        }
        let count = items.len();
        let gone = match replace {
            // The place gone to last is looked for where it is now.
            true => {
                self.sync_places(cx);
                self.places.replace(title, items)
            }
            false => self.places.push(title, items),
        };
        let list = self.places.current();
        for editor in self.all_editors() {
            editor.update(cx, |editor, _| {
                editor.drop_place_anchors(&gone);
                if let Some(list) = list {
                    anchor_places(editor, list);
                }
            });
        }
        script::run_hook(script::LOCATIONS_CHANGED, Vec::new(), window, cx);
        count
    }

    /// Have the lists say where the places in open files are now.
    fn sync_places(&mut self, cx: &App) {
        let editors: Vec<Entity<Editor>> = self.all_editors().cloned().collect();
        for editor in &editors {
            self.note_places(editor, cx);
        }
    }

    /// The list of places in use, for a program: what it is called,
    /// which place was gone to last, from 0, which list of how many it
    /// is, from 1, and its places as they are now. `nil` with no list.
    pub(crate) fn places_value(&mut self, cx: &App) -> Value {
        self.sync_places(cx);
        let Some(list) = self.places.current() else {
            return Value::Nil;
        };
        let (at, lists) = self.places.position();
        let places = list.items.iter().enumerate();
        let places =
            places.map(|(index, place)| crate::host::place(&self.root, place, Some(index)));
        crate::host::record([
            ("title", Value::from(list.title.as_str())),
            (
                "index",
                list.index
                    .map_or(Value::Nil, |index| Value::Int(index as i64)),
            ),
            ("count", Value::Int(list.items.len() as i64)),
            ("list", Value::Int(at as i64)),
            ("lists", Value::Int(lists as i64)),
            ("places", Value::list(places)),
        ])
    }

    /// The tab of `editor` is going: its places stay in their lists
    /// where the text had them.
    fn note_places(&mut self, editor: &Entity<Editor>, cx: &App) {
        let editor = editor.read(cx);
        let Some(path) = &editor.path else {
            return;
        };
        for (anchor, line, col) in editor.place_anchors() {
            self.places.moved(anchor.list, anchor.item, path, line, col);
        }
    }

    /// Go to the place at `index` of the list in use, as a jump, and say
    /// which of how many it is. Whether there is such a place.
    pub(crate) fn go_to_place(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.places.current().is_none() {
            self.set_message(NO_PLACES, cx);
        } else if self.places.go(index) {
            self.show_place(window, cx);
            return true;
        } else {
            let list = self.places.current().expect("there is a list");
            let (count, title) = (list.items.len(), &list.title);
            self.set_message(format!("There are {count} {title}"), cx);
        }
        false
    }

    /// Go `by` places on in the list in use, or back.
    fn step_place(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let step = self.places.step(by);
        let Some(list) = self.places.current() else {
            self.set_message(NO_PLACES, cx);
            return;
        };
        let (count, title) = (list.items.len(), &list.title);
        match step {
            None => self.set_message(format!("There are no {title}"), cx),
            Some(Step::Moved) => self.show_place(window, cx),
            Some(Step::First) => self.set_message(format!("The first of {count} {title}"), cx),
            Some(Step::Last) => self.set_message(format!("The last of {count} {title}"), cx),
        }
    }

    /// Bring up the place of the list in use that was gone to last.
    fn show_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(list) = self.places.current() else {
            return;
        };
        let (Some(index), Some(place)) = (list.index, list.item().cloned()) else {
            return;
        };
        let id = list.id;
        script::run_hook(script::LOCATIONS_CHANGED, Vec::new(), window, cx);
        let said = format!("{} of {} {}", index + 1, list.items.len(), list.title);
        // A path with nothing at it would open as a new file.
        let open = |editor: &Editor| editor.path.as_deref() == Some(place.path.as_path());
        if !place.path.exists() && self.find_tab(cx, open).is_none() {
            let file = self.relative(&place.path);
            self.set_message(format!("{said}: {file} is no longer there"), cx);
            return;
        }
        let here = self.active_editor().and_then(|editor| {
            let editor = editor.read(cx);
            Some((editor.path.clone()?, editor.vim.cursor))
        });
        let Some(editor) = self.open_path(&place.path, window, cx) else {
            return;
        };
        if let Some((path, offset)) = here {
            self.push_jump(path, offset);
        }
        // Where its text went, in a file that was open since.
        editor.update(cx, |editor, cx| {
            match (editor.place_anchor(id, index), place.utf16) {
                (Some(offset), _) => editor.goto_offset(offset, cx),
                (None, true) => {
                    let at = lsp::Position::new(place.line as u32, place.col as u32);
                    editor.goto_position(at, cx)
                }
                (None, false) => editor.goto_line_col(place.line, place.col, cx),
            }
        });
        let text = place.text.lines().next().unwrap_or_default().trim();
        match text.is_empty() {
            true => self.set_message(said, cx),
            false => self.set_message(format!("{said}: {text}"), cx),
        }
    }

    /// Use the list of places before the one in use (`older`), or the
    /// one after it, and say which it is. The cursor stays.
    fn other_places(&mut self, older: bool, window: &Window, cx: &mut Context<Self>) {
        if self.places.current().is_none() {
            self.set_message(NO_PLACES, cx);
            return;
        }
        let there = match older {
            true => self.places.older(),
            false => self.places.newer(),
        };
        if !there {
            let which = if older { "older" } else { "newer" };
            self.set_message(format!("There is no {which} list of places"), cx);
            return;
        }
        let list = self.places.current().expect("there is a list");
        let (count, title) = (list.items.len(), &list.title);
        let (at, lists) = self.places.position();
        let said = match list.index {
            Some(index) => format!("{title}, {} of {count} (list {at} of {lists})", index + 1),
            None => format!("{title}, {count} (list {at} of {lists})"),
        };
        self.set_message(said, cx);
        script::run_hook(script::LOCATIONS_CHANGED, Vec::new(), window, cx);
    }

    // ---- editor events -------------------------------------------------

    fn on_editor_event(
        &mut self,
        editor: &Entity<Editor>,
        event: &EditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            // Cleared before the key runs, not after: the events a key
            // causes arrive ahead of its `Changed`, and one of them may be
            // the message to show.
            EditorEvent::KeyPress => {
                self.message = None;
                // Clicked into, an editor of another pane has the keys:
                // what programs act on is that pane's.
                if self.active_editor() != Some(editor)
                    && let Some((pane, tab)) = self.find_item(|tab| tab.editor() == Some(editor))
                {
                    self.focused = pane;
                    self.activate(tab, window, cx);
                }
            }
            EditorEvent::Pending(pending) => {
                let pending = pending.as_ref().map(script::editor_pending);
                script::keys_pending(pending.unwrap_or(med_lisp::Value::Nil), window, cx);
            }
            EditorEvent::Changed => {
                // A terminal's copy put into insert mode: the terminal
                // has the keys again, as in vim.
                if editor.read(cx).vim.mode.is_insert()
                    && let Some((pane, tab)) = self.find_item(|tab| {
                        matches!(tab, Item::Terminal { normal: Some(copy), .. } if copy == editor)
                    })
                {
                    self.terminal_insert(pane, tab, window, cx);
                    return;
                }
                cx.notify();
                if self.active_editor() == Some(editor) {
                    self.editor_changed(window, cx);
                }
            }
            EditorEvent::Message(message) => self.set_message(message.clone(), cx),
            EditorEvent::Ex { range, line } => self.run_ex(line, *range, window, cx),
            EditorEvent::Operate {
                name,
                start,
                end,
                linewise,
            } => match cx.global::<Commands>().handler(name) {
                Some(Handler::Operator(function)) => {
                    script::run_operator(function, *start, *end, *linewise, window, cx);
                }
                _ => self.set_message(format!("Unknown operator: {name}"), cx),
            },
            EditorEvent::Command { name, args } => self.run_command(name, args, window, cx),
            EditorEvent::OpenLocation { path, position } => {
                self.open_location(path, *position, window, cx)
            }
            EditorEvent::Locations { what, keep, places } => {
                // Each is called by its label, or else by its line when
                // the file is at hand: as its tab has it, which is what
                // the server counted in, or else as it is on disk.
                let open = self.open_texts(cx);
                let mut files: HashMap<PathBuf, Option<String>> = HashMap::new();
                let places: Vec<PlaceItem> = places
                    .iter()
                    .filter_map(|place| {
                        let path = uri_to_path(&place.location.uri)?;
                        let start = place.location.range.start;
                        let (line, col) = (start.line as usize, start.character as usize);
                        let file = match open.get(&path) {
                            Some(text) => Some(text.as_str()),
                            None => (files.entry(path.clone()))
                                .or_insert_with(|| std::fs::read_to_string(&path).ok())
                                .as_deref(),
                        };
                        let said = file.and_then(|text| text.lines().nth(line));
                        // In a file that is not open, the column is
                        // counted in chars once and for all.
                        let (col, utf16) = match said {
                            Some(said) if !open.contains_key(&path) => {
                                (crate::host::utf16_to_chars(said, col), false)
                            }
                            _ => (col, true),
                        };
                        let text = place.label.clone();
                        let text = text.unwrap_or_else(|| said.unwrap_or_default().trim().into());
                        Some(PlaceItem {
                            path,
                            line,
                            col,
                            utf16,
                            text,
                            extra: Vec::new(),
                        })
                    })
                    .collect();
                let first = places.first().cloned();
                // They stay, to be gone through one by one: a program
                // that lists them is told which of the list each is.
                let keep = *keep && first.is_some();
                let list = Value::list(places.iter().enumerate().map(|(index, place)| {
                    crate::host::place(&self.root, place, keep.then_some(index))
                }));
                if keep {
                    self.keep_places(what, places.clone(), false, window, cx);
                }
                // A program lists them to choose from. With none to, the
                // first is as good as any.
                if script::run_hook("locations", vec![list], window, cx) {
                } else if keep {
                    self.go_to_place(0, window, cx);
                } else if let Some(first) = first {
                    if let Some(from) = editor.read(cx).path.clone() {
                        let offset = editor.read(cx).vim.cursor;
                        self.push_jump(from, offset);
                    }
                    let at = lsp::Position::new(first.line as u32, first.col as u32);
                    self.open_location(&first.path, at, window, cx);
                    let count = places.len();
                    self.set_message(format!("The first of {count} {what}"), cx);
                }
            }
            EditorEvent::WorkspaceEdit(edit) => {
                self.apply_workspace_edit(edit.clone(), window, cx);
            }
            EditorEvent::Run { command, cwd } => {
                let cwd = cwd.clone().unwrap_or_else(|| self.root.clone());
                let split = cx.global::<crate::Settings>().terminal_split;
                if self
                    .open_terminal(Some(command.clone()), cwd, true, split, window, cx)
                    .is_none()
                {
                    self.set_message(format!("Could not run {command}"), cx);
                }
            }
            EditorEvent::OpenFile(path) => {
                self.open_path(path, window, cx);
            }
            EditorEvent::GitMarkClicked(line) => {
                let line = med_lisp::Value::Int(*line as i64 + 1);
                script::run_hook(script::GIT_MARK_CLICKED, vec![line], window, cx);
            }
            EditorEvent::OpenUrl(url) => {
                cx.open_url(url);
                self.set_message(format!("Opening {url}"), cx);
            }
            EditorEvent::Show {
                name,
                text,
                language,
            } => {
                self.open_scratch(name, Some(text), None, window, cx);
                if let (Some(language), Some(shown)) = (language, self.active_editor().cloned()) {
                    shown.update(cx, |shown, cx| {
                        shown.set_language(language);
                        cx.notify();
                    });
                }
            }
            EditorEvent::PushJump(offset) => {
                if let Some(path) = editor.read(cx).path.clone() {
                    self.push_jump(path, *offset);
                }
            }
        }
    }

    /// Make the edit a server asked for: its changes to text, in the
    /// tabs that have the files and on disk for the rest, and the files
    /// it makes or moves between them. A file is not made or moved over
    /// what is there already, and none is deleted: the edit stops there,
    /// and at any file that cannot be made or moved. How many changes to
    /// text were made, in how many files.
    pub(crate) fn apply_workspace_edit(
        &mut self,
        edit: lsp::WorkspaceEdit,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (usize, usize) {
        use crate::lsp::EditStep;
        let (mut changes, mut files, mut written) = (0, 0, false);
        let mut moved = 0;
        let mut failed = None;
        let taken = |path: &Path| format!("{}: there is something there already", path.display());
        let no = |path: &Path, error: std::io::Error| format!("{}: {error}", path.display());
        for step in crate::lsp::edit_steps(edit) {
            let (path, edits) = match step {
                EditStep::Text(path, edits) => (path, edits),
                EditStep::Create { path, keep, .. } => {
                    let made = match path.symlink_metadata() {
                        Ok(_) if keep => Ok(false),
                        Ok(_) => Err(taken(&path)),
                        Err(_) => {
                            let parent = path.parent().map_or(Ok(()), std::fs::create_dir_all);
                            let made = parent.and_then(|()| std::fs::write(&path, ""));
                            made.map(|()| true).map_err(|error| no(&path, error))
                        }
                    };
                    match made {
                        Ok(made) => moved += usize::from(made),
                        Err(problem) => {
                            failed = Some(problem);
                            break;
                        }
                    }
                    continue;
                }
                EditStep::Rename { from, to, keep, .. } => {
                    let done = match (from.symlink_metadata(), to.symlink_metadata()) {
                        (Err(error), _) => Err(no(&from, error)),
                        (Ok(_), Ok(_)) if keep => Ok(false),
                        (Ok(_), Ok(_)) => Err(taken(&to)),
                        (Ok(_), Err(_)) => {
                            let parent = to.parent().map_or(Ok(()), std::fs::create_dir_all);
                            let done = parent.and_then(|()| std::fs::rename(&from, &to));
                            done.map(|()| true).map_err(|error| no(&to, error))
                        }
                    };
                    match done {
                        Ok(true) => {
                            self.renamed(&from, &to, cx);
                            moved += 1;
                        }
                        Ok(false) => {}
                        Err(problem) => {
                            failed = Some(problem);
                            break;
                        }
                    }
                    continue;
                }
                EditStep::Delete(path) => {
                    failed = Some(format!("{}: not deleted, as the edit asks", path.display()));
                    break;
                }
            };
            let open = self
                .all_editors()
                .find(|tab| tab.read(cx).path.as_deref() == Some(path.as_path()))
                .cloned();
            let applied = match open {
                Some(tab) => tab.update(cx, |editor, cx| editor.apply_text_edits(&edits, cx)),
                None => match std::fs::read_to_string(&path) {
                    Ok(text) => {
                        let mut buf = med_core::Buffer::new(&text);
                        let (applied, _) = crate::editor::apply_edits(&mut buf, &edits, 0);
                        // A buffer ends its last line; a file that did
                        // not, as one just made, is not given the end
                        // the edits were not made for.
                        let mut after = buf.to_disk_string();
                        if !text.ends_with('\n') && after.ends_with('\n') {
                            after.pop();
                            if after.ends_with('\r') {
                                after.pop();
                            }
                        }
                        match crate::atomic::write(&path, after.as_bytes()) {
                            Ok(()) => written |= applied > 0,
                            Err(error) => failed = Some(no(&path, error)),
                        }
                        applied
                    }
                    Err(error) => {
                        failed = Some(no(&path, error));
                        0
                    }
                },
            };
            if applied > 0 {
                changes += applied;
                files += 1;
            }
        }
        let done = match moved {
            0 => format!("{changes} change(s) in {files} file(s)"),
            _ => format!("{changes} change(s) in {files} file(s), {moved} file(s) made or moved"),
        };
        self.set_message(failed.unwrap_or(done), cx);
        if written || moved > 0 {
            self.files_changed(window, cx);
        }
        (changes, files)
    }

    /// Before `from` is moved to `to`: have the language servers that
    /// asked say what else is to change, as the places that import it,
    /// and make those changes. They are waited for a moment, and no more.
    pub(crate) fn will_rename(
        &mut self,
        from: &Path,
        to: &Path,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = self.lsp.read(cx).will_rename_files(from, to) else {
            return;
        };
        let executor = cx.foreground_executor().clone();
        match executor.block_with_timeout(RENAME_WAIT, request) {
            Ok(edits) => {
                for edit in edits {
                    self.apply_workspace_edit(edit, window, cx);
                }
            }
            Err(_) => {
                let slow = "The language servers did not say in time what else is to change";
                self.set_message(slow, cx);
            }
        }
    }

    /// After `from`, a directory or not, was moved to `to`: tell the
    /// language servers that asked.
    pub(crate) fn did_rename(&mut self, from: &Path, to: &Path, dir: bool, cx: &mut Context<Self>) {
        self.lsp.read(cx).did_rename_files(from, to, dir);
    }

    /// The text of each file open in a tab, as it is there.
    pub(crate) fn open_texts(&self, cx: &App) -> HashMap<PathBuf, String> {
        self.all_editors()
            .filter_map(|editor| {
                let editor = editor.read(cx);
                Some((editor.path.clone()?, editor.buf.text()))
            })
            .collect()
    }

    // ---- panels --------------------------------------------------------

    /// The view of the panel `name`, made if this is the first it is
    /// asked for.
    pub(crate) fn panel_view(
        &mut self,
        name: &SharedString,
        cx: &mut Context<Self>,
    ) -> Entity<PanelView> {
        let workspace = cx.weak_entity();
        self.user_panels
            .entry(name.clone())
            .or_insert_with(|| cx.new(|cx| PanelView::new(name.clone(), workspace, cx)))
            .clone()
    }

    /// Panels were put up or away. One that went away with the keyboard
    /// gives it back to where it was, if that is a panel still up, or else
    /// to the editor.
    pub(crate) fn panels_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let panels = cx.global::<UserPanels>();
        let ws = Some(cx.entity_id());
        let shown: Vec<Entity<PanelView>> = self
            .user_panels
            .iter()
            .filter(|(name, _)| panels.is_shown(name, ws))
            .map(|(_, view)| view.clone())
            .collect();
        let gone = self
            .user_panels
            .iter()
            .find(|(name, view)| !panels.is_shown(name, ws) && view.read(cx).has_focus(window, cx));
        if let Some((_, view)) = gone {
            let back = view.clone().update(cx, |view, _| view.take_return());
            match back.filter(|back| shown.iter().any(|view| view.read(cx).owns(back, cx))) {
                Some(back) => back.focus(window, cx),
                None => self.focus_editor(window, cx),
            }
        }
        cx.notify();
    }

    /// Open `path` and go to a line and column of it, counted from 0.
    /// Where the editor was is remembered, so that ctrl-o gets back.
    pub(crate) fn open_at(
        &mut self,
        path: &Path,
        position: Option<(usize, usize)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let here = self.active_editor().and_then(|editor| {
            let editor = editor.read(cx);
            Some((editor.path.clone()?, editor.vim.cursor))
        });
        if let Some((path, offset)) = here {
            self.push_jump(path, offset);
        }
        match self.open(path, true, window, cx) {
            Opened::Editor(editor) => {
                if let Some((line, col)) = position {
                    editor.update(cx, |editor, cx| editor.goto_line_col(line, col, cx));
                }
                true
            }
            // The program's function will open it: it is opened.
            Opened::ByProgram => true,
            Opened::Failed => {
                self.focus_editor(window, cx);
                false
            }
        }
    }

    pub fn open_location(
        &mut self,
        path: &Path,
        position: lsp::Position,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = self.open_path(path, window, cx) {
            editor.update(cx, |editor, cx| editor.goto_position(position, cx));
        }
    }

    // ---- commands ------------------------------------------------------

    /// Run a command by name on the view it belongs to.
    pub fn run_command(
        &mut self,
        name: &str,
        args: &Args,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match cx.global::<Commands>().handler(name) {
            Some(Handler::Workspace(run)) => run(self, args, window, cx),
            Some(Handler::Editor(run)) => {
                let item = self.active_item().cloned();
                if let Some(editor) = item.as_ref().and_then(Item::editor) {
                    editor.update(cx, |editor, cx| run(editor, args, cx));
                } else if let Some(terminal) = item.as_ref().and_then(Item::terminal) {
                    // Of what an editor does, a terminal only copies what
                    // the mouse selected, and pastes.
                    match name {
                        "editor.paste" => {
                            if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                                terminal.update(cx, |terminal, _| terminal.paste(&text));
                            }
                        }
                        "editor.copy" => {
                            let copied = terminal.update(cx, |terminal, cx| terminal.copy(cx));
                            if !copied {
                                self.set_message("Nothing is selected", cx);
                            }
                        }
                        _ => {}
                    }
                }
            }
            Some(Handler::Script(function)) => {
                script::run_command(function, args.clone(), window, cx);
            }
            Some(Handler::Operator(_)) => {
                let how = format!("{name} is an operator: bind it to a key");
                self.set_message(how, cx);
            }
            None => self.set_message(format!("Unknown command: {name}"), cx),
        }
    }

    /// Put the cursor where the command line said in each file, then run
    /// its commands (`-c`) one after another, as if each were typed after
    /// `:`. Done once the window is up: after the init file and the
    /// `opened` hook.
    pub fn start(
        &mut self,
        files: &[crate::cli::FileArg],
        commands: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for file in files {
            let Some(line) = file.line else { continue };
            let path = file
                .path
                .canonicalize()
                .unwrap_or_else(|_| file.path.clone());
            let found = self.find_tab(cx, |editor| editor.path.as_deref() == Some(path.as_path()));
            let editor = found.and_then(|(pane, tab)| self.panes[pane].tabs[tab].editor().cloned());
            if let Some(editor) = editor {
                // 1-based; a 0 from elsewhere is the first.
                let line = line.saturating_sub(1);
                let column = file.column.unwrap_or(1).saturating_sub(1);
                editor.update(cx, |editor, cx| editor.goto_line_col(line, column, cx));
            }
        }
        self.run_commands(commands.into(), window, cx);
    }

    /// Run the first of `commands`, and the rest once what it did is done:
    /// a command the engine leaves to the workspace (`:vs`) is done after
    /// the editor is, and must be before the next one runs.
    fn run_commands(
        &mut self,
        mut commands: std::collections::VecDeque<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(command) = commands.pop_front() else {
            return;
        };
        let command = command.trim();
        let command = command.strip_prefix(':').unwrap_or(command);
        match self.active_editor().cloned() {
            Some(editor) => editor.update(cx, |editor, cx| editor.ex(command, cx)),
            None => self.run_ex(command, None, window, cx),
        }
        cx.defer_in(window, move |this, window, cx| {
            this.run_commands(commands, window, cx)
        });
    }

    /// An ex command line the vim engine left to us: `name[!] [argument]`,
    /// or `!command`, which has no space after its name. `range` is the
    /// lines it was given before the name, for a command that uses them.
    fn run_ex(
        &mut self,
        command: &str,
        range: Option<(usize, usize)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ((name, arg), bang) = match command.strip_prefix('!') {
            Some(rest) => (("!", rest.trim()), false),
            None => {
                let (name, arg) = match command.split_once(char::is_whitespace) {
                    Some((name, arg)) => (name, arg.trim()),
                    None => (command, ""),
                };
                match name.strip_suffix('!') {
                    Some(name) => ((name, arg), true),
                    None => ((name, arg), false),
                }
            }
        };
        match cx.global::<Commands>().resolve_ex(name) {
            Some(name) => {
                let args = Args {
                    count: None,
                    arg: arg.to_string(),
                    bang,
                    range,
                };
                self.run_command(&name, &args, window, cx);
            }
            None => self.set_message(format!("Not an editor command: {command}"), cx),
        }
    }

    // ---- rendering -----------------------------------------------------

    /// The panes as the layout places them, split by lines, each part as
    /// big as its weight says. `path` is the parts down to `layout`, for a
    /// drag of a line to find its split by.
    fn render_layout(&self, layout: &Layout, path: &[usize], cx: &mut Context<Self>) -> AnyElement {
        match layout {
            Layout::Pane(id) => self.render_pane(*id, cx),
            Layout::Split(axis, parts, weights) => {
                let line = cx.theme().border;
                let row = *axis == Axis::Row;
                let parts: Vec<AnyElement> = parts
                    .iter()
                    .zip(weights)
                    .enumerate()
                    .map(|(index, (part, weight))| {
                        let mut inner = path.to_vec();
                        inner.push(index);
                        let drag = LineDrag {
                            path: path.to_vec(),
                            index,
                        };
                        div()
                            .relative()
                            .flex_1()
                            .flex_grow(*weight)
                            .min_w_0()
                            .min_h_0()
                            .flex()
                            .border_color(line)
                            .when(index > 0 && row, |el| el.border_l_1())
                            .when(index > 0 && !row, |el| el.border_t_1())
                            .child(self.render_layout(part, &inner, cx))
                            .when(index > 0, |el| el.child(line_handle(drag, row)))
                            .into_any_element()
                    })
                    .collect();
                let path = path.to_vec();
                let axis = *axis;
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .when(row, |el| el.flex_row())
                    .when(!row, |el| el.flex_col())
                    .children(parts)
                    // The line follows the mouse anywhere in the window
                    // while it is dragged, as a share of this split.
                    .on_drag_move::<LineDrag>(cx.listener(
                        move |this, event: &DragMoveEvent<LineDrag>, _, cx| {
                            let drag = event.drag(cx).clone();
                            if drag.path != path {
                                return;
                            }
                            let (bounds, at) = (event.bounds, event.event.position);
                            let share = match axis {
                                Axis::Row => (at.x - bounds.origin.x) / bounds.size.width,
                                Axis::Column => (at.y - bounds.origin.y) / bounds.size.height,
                            };
                            if share.is_finite() {
                                this.layout.move_line(&drag.path, drag.index, share);
                                cx.notify();
                            }
                        },
                    ))
                    .into_any_element()
            }
        }
    }

    /// A pane: its tabs, and the one shown.
    fn render_pane(&self, id: PaneId, cx: &mut Context<Self>) -> AnyElement {
        let Some(index) = self.pane_index(id) else {
            return div().into_any_element();
        };
        let pane = &self.panes[index];
        let muted = cx.theme().muted_foreground;
        let center = match pane.tabs.get(pane.active) {
            Some(item) => div().flex_1().min_h_0().child(item.view()),
            None => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(muted)
                .child("No file open  ·  :e name opens one"),
        };
        div()
            .id(("pane", id))
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            // A click in another pane gives it the keys.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    if let Some(pane) = this.pane_index(id)
                        && pane != this.focused
                    {
                        this.focus_pane(pane, window, cx);
                    }
                }),
            )
            .when(!pane.tabs.is_empty(), |el| {
                el.child(self.render_tabs(index, cx))
            })
            .child(center)
            .into_any_element()
    }

    fn render_tabs(&self, pane: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (border, tab_bar, active_bg, muted, fg) = (
            theme.border,
            theme.tab_bar,
            theme.background,
            theme.muted_foreground,
            theme.foreground,
        );
        let focused = pane == self.focused;
        let id = self.panes[pane].id;
        let shown = self.panes[pane].active;
        // Before a tab's own: the pane has the keys first.
        let go = move |this: &mut Self| {
            if let Some(pane) = this.pane_index(id) {
                this.focused = pane;
            }
        };
        div()
            .id("tabs")
            .flex()
            .flex_shrink_0()
            .h(px(32.))
            .bg(tab_bar)
            .border_b_1()
            .border_color(border)
            .overflow_x_scroll()
            .children(
                self.panes[pane]
                    .tabs
                    .iter()
                    .enumerate()
                    .map(|(index, tab)| {
                        let active = index == shown;
                        div()
                            .id(("tab", index))
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .h_full()
                            .border_r_1()
                            .border_color(border)
                            // The shown tab of a pane without the keys is lit, but
                            // its name is not.
                            .text_color(if active && focused { fg } else { muted })
                            .when(active, |el| el.bg(active_bg))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                go(this);
                                this.activate(index, window, cx);
                            }))
                            .child(tab.title(cx))
                            .child(
                                div()
                                    .id(("tab-close", index))
                                    .w(px(14.))
                                    .text_color(muted)
                                    .hover(|el| el.text_color(fg))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        go(this);
                                        this.close_tab(index, false, window, cx);
                                    }))
                                    .child(if tab.is_dirty(cx) { "●" } else { "×" }),
                            )
                    }),
            )
    }

    /// The panel a program draws in place of a bar of the window, if any.
    fn bar_view(&mut self, at: At, cx: &mut Context<Self>) -> Option<Entity<PanelView>> {
        let ws = Some(cx.entity_id());
        let name = cx.global::<UserPanels>().bar(at, ws).cloned()?;
        Some(self.panel_view(&name, cx))
    }

    /// The title bar, which the window leaves to be drawn: a program's
    /// panel at `'title`, or the project's directory, which a click on
    /// switches from.
    fn render_title(&mut self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bar = TitleBar::new();
        match self.bar_view(At::Title, cx) {
            Some(view) => bar.child(div().size_full().child(view)),
            None => {
                let (muted, foreground) = (cx.theme().muted_foreground, cx.theme().foreground);
                let hover = cx.theme().list_hover;
                let directory = div()
                    .id("title-directory")
                    .px_2()
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(move |el| el.bg(hover).text_color(foreground))
                    // Not the start of dragging the window.
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.run_command("workspace.switch_project", &Args::default(), window, cx);
                    }))
                    .child(self.directory());
                bar.child(
                    div()
                        .flex_1()
                        .flex()
                        .justify_center()
                        .text_color(muted)
                        .text_size(rems(0.75))
                        // Centred on the window rather than on what the
                        // traffic lights leave of it.
                        .when(cfg!(target_os = "macos") && !window.is_fullscreen(), |el| {
                            el.mr(px(80.))
                        })
                        .child(directory),
                )
            }
        }
    }

    /// The status bar: a program's panel at `'status`, or the window's own.
    /// Whether the popup that says how to get keys is up: while no key is
    /// bound, until it is put away, and not while `:` is being typed.
    pub(crate) fn welcome_shown(&self, cx: &App) -> bool {
        let typing = self
            .cmdline_editor(cx)
            .is_some_and(|editor| editor.read(cx).vim.cmdline().is_some());
        !self.welcome_closed && !typing && defaults::no_keys_reason(cx).is_some()
    }

    /// An editor with no keys is not broken: what is missing, and the
    /// command that puts it there, over the editor. It does not take the
    /// keyboard: `:` goes on working, and puts it aside while it is typed.
    fn render_welcome(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.welcome_shown(cx) {
            return None;
        }
        let reason = defaults::no_keys_reason(cx)?;
        let theme = cx.theme();
        let (popover, popover_foreground) = (theme.popover, theme.popover_foreground);
        let (border, muted, accent) = (theme.border, theme.muted_foreground, theme.primary);
        let mono = crate::mono_font(cx);
        let code = move |text: &'static str| {
            div()
                .px_1()
                .rounded_sm()
                .bg(accent.opacity(0.12))
                .font(mono.clone())
                .child(text)
        };
        let panel = div()
            .id("welcome")
            .w(px(560.))
            .p_5()
            .flex()
            .flex_col()
            .gap_3()
            .bg(popover)
            .text_color(popover_foreground)
            .border_1()
            .border_color(border)
            .rounded_md()
            .shadow_lg()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.welcome_closed = true;
                cx.notify();
            }))
            .child(
                div()
                    .text_size(rems(1.))
                    .font_weight(FontWeight::BOLD)
                    .child("No keys are bound"),
            )
            .child(div().child(format!(
                "med binds no key by itself: they come from the init file, and {reason}"
            )))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child("Type this and press enter:")
                    .child(
                        div()
                            .py_2()
                            .px_3()
                            .rounded_md()
                            .border_1()
                            .border_color(accent.opacity(0.5))
                            .bg(accent.opacity(0.08))
                            .text_size(rems(0.9375))
                            .font(crate::mono_font(cx))
                            .child(":install_default_config"),
                    )
                    .child("It writes an init file that uses med's examples, vim's keys and the rest, and runs it; :plugin.install! then installs them from GitHub."),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .text_color(muted)
                    .child(code(":install_default_config!"))
                    .child("writes over files of your own of those names;")
                    .child(code(":help"))
                    .child("lists every command. Escape puts this away."),
            );
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .justify_center()
                .items_start()
                .pt(px(96.))
                .child(panel)
                .into_any_element(),
        )
    }

    fn render_status_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let bar = match self.bar_view(At::Status, cx) {
            Some(view) => div()
                .w_full()
                .flex_shrink_0()
                .child(view)
                .into_any_element(),
            None => self.render_status(cx).into_any_element(),
        };
        // Over the bar, whoever draws it, so a status bar of one's own
        // has the matches too. Where the bar is is kept every frame, for
        // the menu to be in place the first time it shows.
        let left = self.status_bar_left.clone();
        let measure = canvas(
            move |bounds, _, _| left.set(Some(bounds.origin.x)),
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        div()
            .relative()
            .w_full()
            .flex_shrink_0()
            .child(bar)
            .child(measure)
            // The workspace's `:` line has the keyboard while it is open,
            // and so is drawn, to nothing: the bar shows it.
            .children(self.open_line(cx).map(|line| {
                div()
                    .absolute()
                    .size_0()
                    .overflow_hidden()
                    .child(line.clone())
            }))
            .children(
                self.render_cmdline_menu(cx)
                    .map(|menu| div().absolute().top_0().left_0().child(menu)),
            )
            .into_any_element()
    }

    /// The `:` line's matches while `Tab` goes through them, opening up
    /// from the bar under the word they go in, the one on the line
    /// highlighted.
    fn render_cmdline_menu(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let editor = self.cmdline_editor(cx)?.read(cx);
        let (matches, selected) = editor.cmdline_matches()?;
        // The names line up with the word they go in, where the bar has a
        // caret to tell where that is; else the menu is at the bar's left.
        // A row's text starts its padding and the border in.
        let theme = cx.theme();
        // `px_2` and a pixel of border, `rem` being the theme's font size.
        let text_inset = theme.font_size * 0.5 + px(1.);
        let x = match (editor.cmdline_word_x(), self.status_bar_left.get()) {
            (Some(word), Some(bar)) => (word - bar - text_inset).round(),
            _ => px(4.),
        };
        let first = selected.map_or(0, |at| (at + 1).saturating_sub(CMDLINE_MENU_ROWS));
        let rows = matches
            .iter()
            .enumerate()
            .skip(first)
            .take(CMDLINE_MENU_ROWS)
            .map(|(row, name)| {
                div()
                    .flex()
                    .items_center()
                    .px_2()
                    .h(rems(1.375))
                    .whitespace_nowrap()
                    .when(Some(row) == selected, |el| el.bg(theme.list_active))
                    .child(name.clone())
            })
            .collect::<Vec<_>>();
        let count = match selected {
            Some(at) => format!("{}/{}", at + 1, matches.len()),
            None => format!("{}", matches.len()),
        };
        Some(
            deferred(
                anchored()
                    .anchor(Anchor::BottomLeft)
                    .offset(point(x.max(px(0.)), px(-2.)))
                    .snap_to_window()
                    .child(
                        div()
                            .occlude()
                            .min_w(rems(10.))
                            .max_w(rems(40.))
                            .py_1()
                            .bg(theme.popover)
                            .text_color(theme.popover_foreground)
                            .border_1()
                            .border_color(theme.border)
                            .rounded_md()
                            .shadow_md()
                            .text_size(rems(0.75))
                            .font(crate::mono_font(cx))
                            .overflow_hidden()
                            .children(rows)
                            .child(
                                div()
                                    .px_2()
                                    .pt_1()
                                    .text_color(theme.muted_foreground)
                                    .child(count),
                            ),
                    ),
            )
            .with_priority(1),
        )
    }

    fn render_status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let bar = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_3()
            .h(rems(1.625))
            .px_2()
            .bg(theme.status_bar)
            .border_t_1()
            .border_color(border)
            .text_size(rems(0.75))
            .font(crate::mono_font(cx));
        // The workspace's `:` line, opened where there is no editor's.
        if let Some(line) = self.open_line(cx).cloned() {
            return bar
                .child(
                    div()
                        .px_2()
                        .rounded_sm()
                        .bg(theme.primary)
                        .text_color(theme.background)
                        .child(Mode::Command.label()),
                )
                .child(render_cmdline(line, cx));
        }
        if let Some(terminal) = self.active_item().and_then(Item::live_terminal) {
            let title = terminal.read(cx).title();
            return bar
                .child(
                    div()
                        .px_2()
                        .rounded_sm()
                        .bg(theme.success)
                        .text_color(theme.background)
                        .child("TERMINAL"),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_color(muted)
                        .child(self.message.clone().unwrap_or_else(|| {
                            format!("{title}  ·  ctrl-\\ ctrl-n: normal mode").into()
                        })),
                )
                .children(
                    self.branch
                        .as_ref()
                        .map(|name| div().text_color(theme.success).child(format!(" {name}"))),
                );
        }
        let editor_entity = self.active_editor().cloned();
        let Some(editor) = self.active_editor().map(|e| e.read(cx)) else {
            return bar.child(
                div()
                    .text_color(muted)
                    .child(self.message.clone().unwrap_or_else(|| "med".into())),
            );
        };

        let mode = editor.vim.mode;
        let mode_color = match mode {
            Mode::Normal => theme.info,
            Mode::Insert => theme.success,
            Mode::Replace => theme.danger,
            Mode::Visual | Mode::VisualLine | Mode::VisualBlock => theme.warning,
            Mode::Command => theme.primary,
        };
        let name = match &editor.path {
            Some(path) => self.relative(path),
            None => "[No Name]".to_string(),
        };
        let (line, col) = editor.cursor_position();
        let (errors, warnings) = self.lsp.read(cx).diagnostic_counts();
        let server = editor
            .path
            .as_deref()
            .and_then(|path| self.lsp.read(cx).status(path));

        // The command line takes over the left side while it is open.
        let left = match (editor.vim.cmdline(), editor_entity) {
            (Some(_), Some(entity)) => render_cmdline(entity, cx),
            _ => {
                let hint = self
                    .message
                    .clone()
                    .or_else(|| editor.diagnostic_at_cursor().map(|d| d.headline().into()))
                    .unwrap_or_default();
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .gap_3()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(format!(
                        "{name}{}",
                        if editor.is_dirty() { " [+]" } else { "" }
                    ))
                    .child(div().text_color(muted).child(hint))
            }
        };

        bar.child(
            div()
                .px_2()
                .rounded_sm()
                .bg(mode_color)
                .text_color(theme.background)
                .child(mode.label()),
        )
        .child(left)
        .children(editor.vim.recording().map(|register| {
            div()
                .text_color(theme.danger)
                .child(format!("recording @{register}"))
        }))
        .child(
            div()
                .text_color(theme.warning)
                .child(editor.vim.pending_display()),
        )
        .when(errors + warnings > 0, |el| {
            el.child(
                div()
                    .flex()
                    .gap_2()
                    .child(div().text_color(theme.danger).child(format!("E:{errors}")))
                    .child(
                        div()
                            .text_color(theme.warning)
                            .child(format!("W:{warnings}")),
                    ),
            )
        })
        .children(server.map(|s| div().text_color(muted).child(s)))
        .children(
            self.branch
                .as_ref()
                .map(|name| div().text_color(theme.success).child(format!(" {name}"))),
        )
        .child(div().text_color(muted).child(editor.language_name()))
        .child(format!("{line}:{col}"))
    }
}

impl Workspace {
    /// The panels that are up, each with its view.
    fn shown_user_panels(&mut self, cx: &mut Context<Self>) -> Vec<(UserPanel, Entity<PanelView>)> {
        let panels = cx.global::<UserPanels>();
        let shown: Vec<UserPanel> = panels.shown(Some(cx.entity_id())).cloned().collect();
        let defined: Vec<SharedString> = panels.names().map(SharedString::new).collect();
        self.user_panels.retain(|name, _| defined.contains(name));
        shown
            .into_iter()
            .map(|panel| {
                let view = self.panel_view(&panel.name, cx);
                (panel, view)
            })
            .collect()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let user_panels = self.shown_user_panels(cx);
        let panes = self.render_layout(&self.layout, &[], cx);
        let theme = cx.theme();
        let (popover, popover_foreground) = (theme.popover, theme.popover_foreground);
        let line = theme.border;
        // A sidebar, with a line between it and the editor.
        let sidebars = |at: At| {
            user_panels
                .iter()
                .filter(move |(panel, _)| panel.at == at)
                .map(move |(panel, view)| {
                    div()
                        .w(px(panel.width))
                        .flex_shrink_0()
                        .h_full()
                        .border_color(line)
                        .when(at == At::Left, |el| el.border_r_1())
                        .when(at == At::Right, |el| el.border_l_1())
                        // A click in it leaves the keyboard where it was.
                        .on_mouse_down(MouseButton::Left, |_, window, _| {
                            window.prevent_default();
                        })
                        .child(view.clone())
                })
        };
        let border = theme.border;
        let overlay = crate::theme::med_color(crate::theme::MedColor::PopupOverlay, cx);
        let (background, foreground) = (theme.background, theme.foreground);

        // A panel that takes the editor's place: the last one put up.
        let full = user_panels
            .iter()
            .rev()
            .find(|(panel, _)| panel.at == At::Full);
        let body = if let Some((_, view)) = full {
            div().flex_1().min_h_0().child(view.clone())
        } else {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .children(sidebars(At::Left))
                .child(div().flex_1().min_w_0().h_full().flex().child(panes))
                .children(sidebars(At::Right))
        };

        // At the bottom: across the window, as tall as what is in it, and
        // there whatever takes the editor's place.
        let bottoms = user_panels
            .iter()
            .filter(|(panel, _)| panel.at == At::Bottom)
            .map(|(_, view)| {
                div()
                    .w_full()
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(line)
                    // A click in it leaves the keyboard where it was.
                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                        window.prevent_default();
                    })
                    .child(view.clone())
            })
            .collect::<Vec<_>>();

        // A popup: over everything, as tall as what is in it, and put away
        // by a click beside it.
        let popups = user_panels
            .iter()
            .filter(|(panel, _)| panel.at == At::Popup)
            .map(|(panel, view)| {
                let name = panel.name.clone();
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .justify_center()
                    .items_start()
                    .pt(px(72.))
                    .bg(overlay)
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            let ws = Some(cx.entity_id());
                            cx.global_mut::<UserPanels>().hide(&name, ws);
                            // The keyboard stays where it was, unless the
                            // popup had it.
                            window.prevent_default();
                            this.panels_changed(window, cx);
                        }),
                    )
                    .child(
                        div()
                            .w(px(panel.width))
                            .bg(popover)
                            .text_color(popover_foreground)
                            .border_1()
                            .border_color(border)
                            .rounded_md()
                            .overflow_hidden()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(view.clone()),
                    )
            })
            .collect::<Vec<_>>();

        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(background)
            .text_color(foreground)
            // The rest's size, by `ui-font-size`: 13 at the theme's 16.
            .text_size(rems(0.8125))
            .track_focus(&self.focus_handle)
            .key_context("Workspace")
            .on_action(cx.listener(|this, action: &RunCommand, window, cx| {
                this.run_command(&action.0, &Args::default(), window, cx);
            }))
            // Escape puts a popup away before any view gets to see it.
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                // The workspace's `:` line has escape before any popup.
                if event.keystroke.key != "escape" || this.open_line(cx).is_some() {
                    return;
                }
                let ws = cx.entity_id();
                if this.welcome_shown(cx) {
                    this.welcome_closed = true;
                    cx.stop_propagation();
                    cx.notify();
                } else if cx.global_mut::<UserPanels>().hide_popups(ws) {
                    cx.stop_propagation();
                    this.panels_changed(window, cx);
                }
            }))
            .child(self.render_title(window, cx))
            .child(body)
            .children(bottoms)
            .child(self.render_status_bar(cx))
            .children(popups)
            .children(self.render_welcome(cx))
    }
}

/// The `:` line of `editor`, which is open, with its cursor, for the left
/// of the status bar.
fn render_cmdline(editor_entity: Entity<Editor>, cx: &App) -> Div {
    let editor = editor_entity.read(cx);
    let Some((kind, text)) = editor.vim.cmdline() else {
        return div().flex_1();
    };
    let at = editor.vim.cmdline_cursor().unwrap_or(text.len());
    let (head, tail) = text.split_at(at);
    let preedit = editor.cmdline_preedit.clone();
    let (head, tail) = (format!("{kind}{head}"), format!("▏{tail}"));
    // Where the cursor is drawn is where the input method puts its
    // window; it is told again when that moves.
    let caret = canvas(
        move |bounds, window, cx| {
            editor_entity.update(cx, |editor, _| editor.place_cmdline_caret(bounds, window));
        },
        |_, _, _, _| {},
    )
    .w(px(0.))
    .h(px(14.));
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_color(cx.theme().foreground)
        .child(head)
        .child(caret)
        .children(preedit.map(|preedit| div().underline().child(preedit)))
        .child(tail)
}

/// A path given to an ex command, with `~` as the home directory: what
/// `Tab` completes it to. Anything else as it is.
fn from_home(arg: &str) -> PathBuf {
    match (arg.strip_prefix('~'), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with('/') => {
            PathBuf::from(home).join(rest.trim_start_matches('/'))
        }
        _ => PathBuf::from(arg),
    }
}

pub(crate) fn register(commands: &mut Commands) {
    use Handler::Workspace as W;
    commands.register(
        "workspace.save",
        "Write the file; given a name, write it under that name; with ! even if it changed on disk",
        W(|ws, args, window, cx| {
            if !args.arg.is_empty() {
                let path = ws.root.join(from_home(&args.arg));
                if let Some(editor) = ws.active_editor().cloned() {
                    editor.update(cx, |editor, cx| editor.set_path(path, cx));
                }
            }
            ws.save_active(args, window, cx);
        }),
    );
    commands.register(
        "workspace.save_all",
        "Write every changed file; with ! even those changed on disk",
        W(|ws, args, _, cx| {
            let (mut saved, mut failed) = (0, Vec::new());
            for tab in ws.all_editors().cloned().collect::<Vec<_>>() {
                let file = tab.read(cx).scratch.is_none();
                if !(file && tab.read(cx).is_dirty()) {
                    continue;
                }
                match tab.update(cx, |e, cx| e.save(args.bang, cx)) {
                    Ok(()) => saved += 1,
                    Err(error) => failed.push(format!("{error:#}")),
                }
            }
            let message = match failed.len() {
                0 => format!("{saved} file(s) written"),
                n => format!("{saved} file(s) written, {n} not: {}", failed.join("; ")),
            };
            ws.set_message(message, cx);
        }),
    );
    commands.register(
        "workspace.command_line",
        "Open the : command line for the pane being edited, wherever the keyboard is (a panel's tab, a panel); with an argument, that is on the line to start with",
        W(|ws, args, window, cx| ws.open_command_line(&args.arg, window, cx)),
    );
    commands.register(
        "workspace.edit",
        "Open the named file in a tab; with ! and no name, read the file again, dropping unsaved changes",
        W(|ws, args, window, cx| {
            if args.arg.is_empty() && args.bang {
                ws.reload_active(cx);
            } else if args.arg.is_empty() {
                ws.set_message("No file name", cx);
            } else {
                ws.open_path(&from_home(&args.arg), window, cx);
            }
        }),
    );
    // To see what a panic leaves: never in a release.
    #[cfg(debug_assertions)]
    commands.register(
        "workspace.debug_panic",
        "Panic on purpose, as a bug would (in a debug build only)",
        W(|_, args, _, _| panic!("workspace.debug_panic {}", args.arg)),
    );
    commands.register(
        "workspace.recover_list",
        "List the files of the project with unsaved changes kept since a med stopped; with nothing to list them, open the first",
        W(|ws, _, window, cx| ws.recover_list(window, cx)),
    );
    commands.register(
        "workspace.recover",
        "Put in the unsaved changes kept for the file since a med stopped, whatever the file is now; with ! drop them",
        W(|ws, args, _, cx| {
            let editor = match ws.active_item() {
                Some(Item::Panel(_)) => None,
                _ => ws.active_editor().cloned(),
            };
            let message = match editor.filter(|e| e.read(cx).path.is_some()) {
                Some(editor) => editor.update(cx, |editor, cx| editor.recover(args.bang, cx)),
                None => "No file name".to_string(),
            };
            ws.set_message(message, cx);
        }),
    );
    commands.register(
        "workspace.open_as_text",
        "Open the named file in an editor, even one open-with has a program open (without a name: the file the panel's tab shows)",
        W(|ws, args, window, cx| {
            // A viewer's tab is opened with its file's path.
            let shown = || match ws.active_panel_tab(cx)?.arg {
                med_lisp::Value::Str(path) => Some(path.to_string()),
                _ => None,
            };
            let path = match args.arg.is_empty() {
                false => Some(args.arg.clone()),
                true => shown(),
            };
            match path {
                Some(path) => {
                    ws.open_as_text(Path::new(&path), window, cx);
                }
                None => ws.set_message("No file name", cx),
            }
        }),
    );
    commands.register(
        "workspace.close_tab",
        "Close the tab; with ! even if it has unsaved changes",
        W(|ws, args, window, cx| {
            let active = ws.pane().active;
            ws.close_tab(active, args.bang, window, cx);
        }),
    );
    commands.register(
        "workspace.quit",
        "Close the tab, and the application with the last one",
        W(|ws, args, window, cx| {
            // Closing the last tab leaves an empty one; quitting it quits.
            let last = ws.last_tab();
            let session = last.then(|| ws.session_on_quit(cx)).flatten();
            let active = ws.pane().active;
            if ws.close_tab(active, args.bang, window, cx) && last {
                ws.keep_session(session);
                close_window(window, cx);
            }
        }),
    );
    commands.register(
        "workspace.save_and_quit",
        "Write the file, then close its tab",
        W(|ws, args, window, cx| {
            if ws.save_active(args, window, cx) {
                let last = ws.last_tab();
                let session = last.then(|| ws.session_on_quit(cx)).flatten();
                let active = ws.pane().active;
                ws.close_tab(active, true, window, cx);
                if last {
                    ws.keep_session(session);
                    close_window(window, cx);
                }
            }
        }),
    );
    commands.register(
        "workspace.quit_window",
        "Close this window, every tab of it, and med with the last window; with ! even if there are unsaved changes",
        W(|ws, args, window, cx| {
            if !args.bang && !ws.can_quit(cx) {
                return;
            }
            let session = ws.session_on_quit(cx);
            ws.keep_session(session);
            ws.let_unsaved_go(cx);
            close_window(window, cx);
        }),
    );
    commands.register(
        "workspace.quit_all",
        "Quit med, every window; with ! even if there are unsaved changes",
        W(|_, args, _, cx| {
            // The other windows' workspaces are looked at too, which this
            // one's is not to be in the middle of.
            let bang = args.bang;
            cx.defer(move |cx| quit_all(bang, cx));
        }),
    );
    commands.register(
        "workspace.open_project",
        "Open a directory as a project, in a window of its own",
        W(|ws, args, _, cx| {
            let arg = args.arg.trim();
            if arg.is_empty() {
                ws.set_message("No directory", cx);
                return;
            }
            let path = ws.root.join(from_home(arg));
            match path.canonicalize() {
                Ok(dir) if dir.is_dir() => crate::open_project(dir, cx),
                _ => ws.set_message(format!("{} is no directory", path.display()), cx),
            }
        }),
    );
    commands.register(
        "workspace.switch_project",
        "Switch to another project: the picker's list of them, or a directory to choose",
        W(|ws, _, window, cx| {
            if cx.global::<Commands>().get("picker.projects").is_some() {
                ws.run_command("picker.projects", &Args::default(), window, cx);
                return;
            }
            let chosen = cx.prompt_for_paths(PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some("Open Project".into()),
            });
            cx.spawn(async move |_, cx| {
                if let Ok(Ok(Some(paths))) = chosen.await
                    && let Some(dir) = paths.into_iter().next()
                {
                    cx.update(|cx| crate::open_project(dir, cx));
                }
            })
            .detach();
        }),
    );
    commands.register(
        "workspace.save_session",
        "Keep the panes and files open as the project's session, to open again when med starts in it",
        W(|ws, _, _, cx| ws.write_session(cx)),
    );
    commands.register(
        "workspace.next_tab",
        "Go to the next tab",
        W(|ws, _, window, cx| ws.cycle_tab(1, window, cx)),
    );
    commands.register(
        "workspace.prev_tab",
        "Go to the previous tab",
        W(|ws, _, window, cx| ws.cycle_tab(-1, window, cx)),
    );
    commands.register(
        "workspace.alternate_tab",
        "Go back to the tab shown before this one",
        W(|ws, _, window, cx| ws.alternate_tab(window, cx)),
    );
    commands.register(
        "workspace.new_tab",
        "Open an empty tab; given a name, the file in a tab",
        W(|ws, args, window, cx| {
            if !args.arg.is_empty() {
                ws.open_path(&from_home(&args.arg), window, cx);
            } else if !ws
                .tabs()
                .get(ws.pane().active)
                .is_some_and(|tab| tab.is_pristine(cx))
            {
                // An empty tab is one already.
                ws.open_empty(window, cx);
            }
        }),
    );
    commands.register(
        "workspace.close_other_tabs",
        "Close the other tabs of the pane; with ! even those with unsaved changes",
        W(|ws, args, window, cx| ws.close_other_tabs(args.bang, window, cx)),
    );
    commands.register(
        "workspace.split_right",
        "Split the pane: a new one with an empty tab, to the right",
        W(|ws, _, window, cx| ws.split(Axis::Row, window, cx)),
    );
    commands.register(
        "workspace.split_down",
        "Split the pane: a new one with an empty tab, below",
        W(|ws, _, window, cx| ws.split(Axis::Column, window, cx)),
    );
    commands.register(
        "workspace.pane_left",
        "Go to the pane to the left",
        W(|ws, _, window, cx| ws.focus_toward(Direction::Left, window, cx)),
    );
    commands.register(
        "workspace.pane_right",
        "Go to the pane to the right",
        W(|ws, _, window, cx| ws.focus_toward(Direction::Right, window, cx)),
    );
    commands.register(
        "workspace.pane_up",
        "Go to the pane above",
        W(|ws, _, window, cx| ws.focus_toward(Direction::Up, window, cx)),
    );
    commands.register(
        "workspace.pane_down",
        "Go to the pane below",
        W(|ws, _, window, cx| ws.focus_toward(Direction::Down, window, cx)),
    );
    commands.register(
        "workspace.next_pane",
        "Go to the next pane, from the top left round",
        W(|ws, _, window, cx| ws.cycle_pane(1, window, cx)),
    );
    commands.register(
        "workspace.prev_pane",
        "Go to the pane before",
        W(|ws, _, window, cx| ws.cycle_pane(-1, window, cx)),
    );
    commands.register(
        "workspace.close_pane",
        "Close the pane; its tabs go to the pane that gets the keys",
        W(|ws, _, window, cx| ws.close_pane(window, cx)),
    );
    commands.register(
        "workspace.only_pane",
        "Close every other pane; their tabs come into this one",
        W(|ws, _, window, cx| ws.only_pane(window, cx)),
    );
    commands.register(
        "workspace.move_tab_left",
        "Move the tab to the pane left, or to a new one split off there; a pane left with no tab closes",
        W(|ws, _, window, cx| ws.move_tab(Direction::Left, window, cx)),
    );
    commands.register(
        "workspace.move_tab_down",
        "Move the tab to the pane below, or to a new one split off there; a pane left with no tab closes",
        W(|ws, _, window, cx| ws.move_tab(Direction::Down, window, cx)),
    );
    commands.register(
        "workspace.move_tab_up",
        "Move the tab to the pane above, or to a new one split off there; a pane left with no tab closes",
        W(|ws, _, window, cx| ws.move_tab(Direction::Up, window, cx)),
    );
    commands.register(
        "workspace.move_tab_right",
        "Move the tab to the pane right, or to a new one split off there; a pane left with no tab closes",
        W(|ws, _, window, cx| ws.move_tab(Direction::Right, window, cx)),
    );
    commands.register(
        "workspace.exchange_pane",
        "Exchange this pane with the next one beside it, or the one before if it is the last",
        W(|ws, _, _, cx| ws.exchange_pane(cx)),
    );
    commands.register(
        "workspace.rotate_panes",
        "Move the panes beside this one, and it, each one place right or down, the last to the first",
        W(|ws, _, _, cx| ws.rotate_panes(true, cx)),
    );
    commands.register(
        "workspace.rotate_panes_back",
        "Move the panes beside this one, and it, each one place left or up, the first to the last",
        W(|ws, _, _, cx| ws.rotate_panes(false, cx)),
    );
    commands.register(
        "workspace.taller",
        "Make the pane taller by a twentieth of its split, times the count, from the pane beside it",
        W(|ws, args, _, cx| ws.resize_pane(Axis::Column, steps(args), cx)),
    );
    commands.register(
        "workspace.shorter",
        "Make the pane shorter by a twentieth of its split, times the count, from the pane beside it",
        W(|ws, args, _, cx| ws.resize_pane(Axis::Column, -steps(args), cx)),
    );
    commands.register(
        "workspace.wider",
        "Make the pane wider by a twentieth of its split, times the count, from the pane beside it",
        W(|ws, args, _, cx| ws.resize_pane(Axis::Row, steps(args), cx)),
    );
    commands.register(
        "workspace.narrower",
        "Make the pane narrower by a twentieth of its split, times the count, from the pane beside it",
        W(|ws, args, _, cx| ws.resize_pane(Axis::Row, -steps(args), cx)),
    );
    commands.register(
        "workspace.equal_panes",
        "Make every pane as big as the others beside it",
        W(|ws, _, _, cx| {
            ws.layout.equalize();
            cx.notify();
        }),
    );
    commands.register(
        "locations.next",
        "Go to the next place of the list: the next reference to a name, or the one a count further",
        W(|ws, args, window, cx| ws.step_place(steps(args), window, cx)),
    );
    commands.register(
        "locations.prev",
        "Go to the place of the list before this one, or the one a count before",
        W(|ws, args, window, cx| ws.step_place(-steps(args), window, cx)),
    );
    commands.register(
        "locations.first",
        "Go to the first place of the list",
        W(|ws, _, window, cx| {
            ws.go_to_place(0, window, cx);
        }),
    );
    commands.register(
        "locations.last",
        "Go to the last place of the list",
        W(|ws, _, window, cx| {
            let count = ws.places.current().map_or(0, |list| list.items.len());
            ws.go_to_place(count.saturating_sub(1), window, cx);
        }),
    );
    commands.register(
        "locations.go",
        "Go to the place of the list that was gone to last; to the one a number says, from 1, as a count or after the name",
        W(|ws, args, window, cx| {
            let last = ws.places.current().and_then(|list| list.index);
            let index = match (args.arg.trim(), args.count) {
                ("", None) => last.unwrap_or(0),
                ("", Some(count)) => count.saturating_sub(1),
                (number, _) => match number.parse::<usize>() {
                    Ok(number) => number.saturating_sub(1),
                    Err(_) => {
                        ws.set_message(format!("Not the number of a place: {number}"), cx);
                        return;
                    }
                },
            };
            ws.go_to_place(index, window, cx);
        }),
    );
    commands.register(
        "locations.older",
        "Go through the list of places there was before this one",
        W(|ws, _, window, cx| ws.other_places(true, window, cx)),
    );
    commands.register(
        "locations.newer",
        "Go through the list of places there was after this one",
        W(|ws, _, window, cx| ws.other_places(false, window, cx)),
    );
    commands.register(
        "workspace.jump_back",
        "Go back in the jump list",
        W(|ws, _, window, cx| ws.jump(true, window, cx)),
    );
    commands.register(
        "workspace.jump_forward",
        "Go forward in the jump list",
        W(|ws, _, window, cx| ws.jump(false, window, cx)),
    );
    commands.register(
        "workspace.sync",
        "Read again the files that changed on disk",
        W(|ws, _, window, cx| ws.sync_with_disk(window, cx)),
    );
    commands.register(
        "workspace.lsp_log",
        "Show what the language servers said: their messages and their stderr",
        W(|ws, _, window, cx| ws.lsp_log(window, cx)),
    );
    commands.register(
        "workspace.lsp_answer",
        "Answer what a language server asked: its answers, to choose one from",
        W(|ws, _, _, cx| ws.lsp_answer(cx)),
    );
    commands.register(
        "workspace.focus_editor",
        "Go back to the file being edited",
        W(|ws, _, window, cx| ws.focus_editor(window, cx)),
    );
    commands.register(
        "workspace.eval",
        "Evaluate Lisp, as in :eval (bind 'normal \"Q\" \"workspace.quit\")",
        W(|_, args, window, cx| script::eval_from(args.arg.clone(), window, cx)),
    );
    commands.register(
        "workspace.lisp_stats",
        "Show what drawing each panel cost the last time: the steps its programs took, and how long",
        W(|ws, _, window, cx| {
            let report = script::draw_cost_report(cx);
            ws.open_scratch(LISP_STATS_TAB, Some(&report), None, window, cx);
        }),
    );
    commands.register(
        "workspace.reload_init",
        "Forget what programs did, and run the init file again",
        // Not here and now: this window is in the middle of an update, and
        // a program that asked for it (`run`) still has the interpreter.
        W(|_, _, _, cx| cx.defer(reload_init)),
    );
    commands.register(
        "plugin.reload",
        "Forget what programs and plugins did, and run the init file again",
        W(|_, _, _, cx| cx.defer(reload_init)),
    );
    commands.register(
        "workspace.reload_env",
        "Load the project's environment again (login shell, direnv) and restart its language servers",
        W(|ws, _, _, cx| ws.reload_env(cx)),
    );
    commands.register(
        "workspace.help",
        "Show what a command does and how to run it: :help w; with no command, every command",
        W(|ws, args, window, cx| match help::page(&args.arg, cx) {
            Some(page) => {
                ws.open_scratch(help::TAB, Some(&page), None, window, cx);
                if let Some(editor) = ws.active_editor().cloned() {
                    editor.update(cx, |editor, cx| editor.goto_offset(0, cx));
                }
            }
            None => ws.set_message(format!("No help for {}", args.arg), cx),
        }),
    );
    commands.register(
        "workspace.registers",
        "List the registers that hold text, each on a line, in a tab: :reg; with names, as :reg a b, those only",
        W(|ws, args, window, cx| ws.show_registers(&args.arg, window, cx)),
    );
    commands.register(
        "workspace.markdown_preview",
        "Show the Markdown file being edited rendered, in a pane split off to the right; from there, go back",
        W(|ws, _, window, cx| ws.markdown_preview(window, cx)),
    );
    commands.register(
        "workspace.terminal",
        "Go to the terminal, or open one in a pane split off below; from there, go back. Given a command, run it in a new one; with !, a new shell",
        W(|ws, args, window, cx| {
            let command = Some(args.arg.trim().to_string()).filter(|arg| !arg.is_empty());
            ws.terminal(command, args.bang, window, cx);
        }),
    );
    commands.register(
        "workspace.shell",
        "Run a command with the project's $SHELL in the project's root, as :!cargo test, and show what it prints in a tab once it is done; with a range, as :%!sort, give it those lines and put what it prints in their place",
        W(|ws, args, window, cx| {
            let command = args.arg.trim().to_string();
            match args.range {
                Some(lines) => ws.filter(lines, command, cx),
                None => ws.shell(command, window, cx),
            }
        }),
    );
    commands.register(
        "workspace.read",
        "Put a file's text below the cursor's line, as :r notes.txt, or what a command prints, as :r !date; with a line before it, as :3r, below that line",
        W(|ws, args, _, cx| ws.read_into(args.range, args.arg.trim().to_string(), cx)),
    );
    commands.register(
        "workspace.install_default_config",
        "Write an init file that uses med's examples, at this version's tag or the ref given, where the init file is looked for, run it, and list the plugins for :plugin.install! to install (! to overwrite)",
        W(|ws, args, window, cx| match crate::config_dir() {
            Some(dir) => {
                let git_ref = Some(args.arg.trim())
                    .filter(|arg| !arg.is_empty())
                    .map_or_else(defaults::release_ref, str::to_string);
                ws.install_default_config(&dir, Source::GitHub(git_ref), args.bang, window, cx)
            }
            None => ws.set_message("There is no configuration directory: set MED_CONFIG_DIR", cx),
        }),
    );
    commands.register(
        "workspace.install_cli",
        "Put med on the shell's PATH: link it into ~/.local/bin, or the directory given (! to replace a med there)",
        W(|ws, args, _, cx| {
            use crate::cli_install;
            let Some(program) = cli_install::program() else {
                ws.set_message("Cannot tell where the running med is", cx);
                return;
            };
            let arg = args.arg.trim();
            let dir = match arg {
                "" => cli_install::default_dir(),
                _ => Some(cli_install::expand_dir(arg)),
            };
            let Some(dir) = dir else {
                ws.set_message("There is no home directory: give the directory, :install_cli /usr/local/bin", cx);
                return;
            };
            // The PATH of the user's shell, not the bare one an app opened
            // from Finder is given.
            let env = ws.env().get().unwrap_or_else(|| Arc::new(ProjectEnv::inherited()));
            let path = env.get("PATH");
            // Only when no directory is named: then a med on the PATH
            // already (the .deb's /usr/bin/med) is enough.
            let looked_up = path.filter(|_| arg.is_empty());
            let result = cli_install::install(&program, &dir, args.bang, looked_up);
            ws.set_message(
                cli_install::message(&result, &program, path, Asked::Ex),
                cx,
            );
        }),
    );
}

/// Close the window the last tab of was closed: and med with it, if it is
/// the last window.
fn close_window(window: &mut Window, cx: &mut App) {
    if cx.windows().len() > 1 {
        window.remove_window();
    } else {
        cx.quit();
    }
}

/// Have `editor` keep the places of `list` that are in its file.
fn anchor_places(editor: &mut Editor, list: &PlaceList) {
    let Some(path) = editor.path.clone() else {
        return;
    };
    let places = list.items.iter().enumerate();
    let places = places.filter(|(_, place)| place.path == path);
    let places = places.map(|(item, place)| (item, place.line, place.col, place.utf16));
    editor.anchor_places(list.id, places);
}

/// The count a resize or a step through a list was given: how many
/// steps.
fn steps(args: &Args) -> isize {
    args.count.unwrap_or(1) as isize
}

/// How much of its split `<C-w>+` and the like resize a pane by.
const RESIZE_STEP: f32 = 0.05;

/// The line before part `index` of the split at `path`, being dragged.
#[derive(Clone)]
struct LineDrag {
    path: Vec<usize>,
    index: usize,
}

impl Render for LineDrag {
    /// Nothing follows the mouse: the line itself moves.
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// Where a line between two parts of a split can be dragged: a strip
/// along the start of the part after it, over the line, above the panes.
fn line_handle(drag: LineDrag, row: bool) -> impl IntoElement {
    let id = ElementId::Name(format!("pane-line-{:?}-{}", drag.path, drag.index).into());
    div()
        .id(id)
        .absolute()
        .occlude()
        .when(row, |el| {
            el.top_0()
                .bottom_0()
                .left(px(-3.))
                .w(px(6.))
                .cursor_col_resize()
        })
        .when(!row, |el| {
            el.left_0()
                .right_0()
                .top(px(-3.))
                .h(px(6.))
                .cursor_row_resize()
        })
        .on_drag(drag, |drag, _, _, cx| {
            cx.stop_propagation();
            cx.new(|_| drag.clone())
        })
}

/// How long what is open stays as it is before the session is kept.
const SESSION_DELAY: std::time::Duration = std::time::Duration::from_secs(2);

/// How long the language servers are waited for to say what else is to
/// change when a file is moved.
const RENAME_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// The tab `workspace.lsp_log` puts what the language servers said in.
pub(crate) const LSP_LOG: &str = "language servers";

/// The scratch tab `:lisp-stats` shows what drawing the panels cost in.
pub(crate) const LISP_STATS_TAB: &str = "lisp stats";

/// The tab `:!` puts what its command printed in.
pub(crate) const SHELL_OUTPUT: &str = "shell output";

/// The name of the tab `:registers` lists the registers in.
pub(crate) const REGISTERS_TAB: &str = "registers";

/// `command` run by `$SHELL -c` (`/bin/sh` without one) in `dir` and
/// `env`, with nothing to read: what it printed, stdout and stderr through
/// one pipe so that they stay in order, and its exit code, none if a
/// signal stopped it.
fn run_shell(env: &ProjectEnv, command: &str, dir: &Path) -> Result<(String, Option<i32>), String> {
    use std::io::Read as _;
    use std::process::Stdio;
    let shell = env
        .get("SHELL")
        .and_then(|shell| shell.to_str())
        .filter(|shell| !shell.is_empty())
        .unwrap_or("/bin/sh")
        .to_string();
    let (mut reader, writer) = std::io::pipe().map_err(|error| error.to_string())?;
    let out = writer.try_clone().map_err(|error| error.to_string())?;
    let mut run = env.command(&shell);
    run.arg("-c")
        .arg(command)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(writer);
    let child = run.spawn();
    // The command keeps the pipe's ends to write to: until they are gone,
    // the read below would never end.
    drop(run);
    let mut child = child.map_err(|error| format!("{shell}: {error}"))?;
    let mut bytes = Vec::new();
    let read = reader.read_to_end(&mut bytes);
    let status = child.wait().map_err(|error| error.to_string())?;
    read.map_err(|error| error.to_string())?;
    Ok((String::from_utf8_lossy(&bytes).into_owned(), status.code()))
}

/// What a command run by [`run_shell_apart`] printed, what it said was
/// wrong, and how it ended.
struct ShellOutput {
    stdout: String,
    stderr: String,
    code: Option<i32>,
}

impl ShellOutput {
    /// For the status bar, of a command that did not end well: the first
    /// line of what it said was wrong, or how it ended.
    fn failure(&self, command: &str) -> String {
        let end = match self.code {
            Some(code) => format!("exit {code}"),
            None => "stopped by a signal".to_string(),
        };
        match self.stderr.lines().find(|line| !line.trim().is_empty()) {
            Some(line) => format!("{command}: {}", line.trim()),
            None => format!("{command}: {end}"),
        }
    }
}

/// "s" for any number of things but one.
fn plural(count: usize) -> &'static str {
    match count {
        1 => "",
        _ => "s",
    }
}

/// Run `command` with the project's `$SHELL` in `dir`, as [`run_shell`]
/// does, but keep apart what it prints and what it says is wrong, and
/// give it `input` to read.
fn run_shell_apart(
    env: &ProjectEnv,
    command: &str,
    dir: &Path,
    input: Option<String>,
) -> Result<ShellOutput, String> {
    use std::io::Write as _;
    use std::process::Stdio;
    let shell = env
        .get("SHELL")
        .and_then(|shell| shell.to_str())
        .filter(|shell| !shell.is_empty())
        .unwrap_or("/bin/sh")
        .to_string();
    let mut run = env.command(&shell);
    run.arg("-c")
        .arg(command)
        .current_dir(dir)
        .stdin(match input {
            Some(_) => Stdio::piped(),
            None => Stdio::null(),
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = run.spawn().map_err(|error| format!("{shell}: {error}"))?;
    // Written from another thread: a command that prints before it has
    // read everything would else wait for us, and we for it.
    let writer = child.stdin.take().zip(input).map(|(mut stdin, input)| {
        std::thread::spawn(move || {
            // A command that does not read all of it is no error.
            let _ = stdin.write_all(input.as_bytes());
        })
    });
    let output = child
        .wait_with_output()
        .map_err(|error| error.to_string())?;
    if let Some(writer) = writer {
        let _ = writer.join();
    }
    Ok(ShellOutput {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        code: output.status.code(),
    })
}

/// Quit med, keeping each window's session. Unless `bang`, not while a
/// window has unsaved work: that window comes up and says so.
fn quit_all(bang: bool, cx: &mut App) {
    let workspaces = all(cx);
    if !bang {
        for (window, workspace) in &workspaces {
            let unsaved = update(window, workspace, cx, |ws, window, cx| {
                let unsaved = !ws.can_quit(cx);
                if unsaved {
                    window.activate_window();
                }
                unsaved
            });
            if unsaved == Some(true) {
                return;
            }
        }
    }
    for (window, workspace) in &workspaces {
        update(window, workspace, cx, |ws, _, cx| {
            let session = ws.session_on_quit(cx);
            ws.keep_session(session);
            ws.let_unsaved_go(cx);
        });
    }
    cx.quit();
}

/// `path` with the home directory as `~`: `~/code/med`.
pub(crate) fn tilde(path: &str) -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let home = home.filter(|home| home.is_absolute());
    match home
        .as_deref()
        .and_then(|home| Path::new(path).strip_prefix(home).ok())
    {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.to_string(),
    }
}

/// Run the init file again over everything, and tell every window: what
/// went wrong, or which file it was. Each window's panels have a project
/// to show again, with the `opened` hook.
pub(crate) fn reload_init(cx: &mut App) {
    reload_init_after(None, cx);
}

/// [`reload_init`], saying `done` first: what was done that it is run
/// again for.
pub(crate) fn reload_init_after(done: Option<String>, cx: &mut App) {
    if script::busy(cx) {
        cx.defer(move |cx| reload_init_after(done, cx));
        return;
    }
    let ran = script::reload_init(cx);
    let said = script::take_message(cx);
    let said = said.or_else(|| done.is_none().then(|| defaults::no_keys_hint(cx)).flatten());
    let message = match (done, said) {
        (Some(done), Some(said)) => format!("{done}; {said}"),
        (Some(done), None) => done,
        (None, Some(said)) => said,
        (None, None) => match ran {
            Some(path) => format!("Ran {}", path.display()),
            None => "There is no init.mlisp".to_string(),
        },
    };
    for (window, workspace) in all(cx) {
        update(&window, &workspace, cx, |ws, window, cx| {
            ws.set_message(message.clone(), cx);
            script::run_hook("opened", Vec::new(), window, cx);
        });
    }
}

/// Every workspace, with the window it is in: one to a project.
#[derive(Default)]
struct Workspaces(Vec<(AnyWindowHandle, WeakEntity<Workspace>)>);

impl Global for Workspaces {}

/// The workspaces there are, with their windows, the first opened first.
pub(crate) fn all(cx: &App) -> Vec<(AnyWindowHandle, WeakEntity<Workspace>)> {
    let Some(workspaces) = cx.try_global::<Workspaces>() else {
        return Vec::new();
    };
    let open = cx.windows();
    let alive = |(window, workspace): &&(AnyWindowHandle, WeakEntity<Workspace>)| {
        open.contains(window) && workspace.upgrade().is_some()
    };
    workspaces.0.iter().filter(alive).cloned().collect()
}

/// Do something in a workspace and its window. `None` if either is gone.
pub(crate) fn update<T>(
    window: &AnyWindowHandle,
    workspace: &WeakEntity<Workspace>,
    cx: &mut App,
    update: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) -> T,
) -> Option<T> {
    window
        .update(cx, |_, window, cx| {
            workspace.update(cx, |ws, cx| update(ws, window, cx)).ok()
        })
        .ok()
        .flatten()
}
