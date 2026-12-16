//! Panels: sidebars, popups and whole screens that a program defines.
//!
//! ```lisp
//! (def notes '("call Ada" "ship it"))
//!
//! (defpanel 'notes :at 'right :width 240
//!   (fn (panel)
//!     (col :width 'full :height 'full :bg 'sidebar
//!       (text "Notes" :bold true :padding-x 12 :height 32)
//!       (rows notes :grow true
//!         (fn (note) (row :height 24 :padding-x 12 (text note)))))))
//!
//! (show-panel 'notes)    (hide-panel 'notes)
//! (toggle-panel 'notes)  (panel-shown? 'notes)
//! (focus-panel 'notes)   (panel-focused? 'notes)
//! (bind 'notes "q" "user.close-notes")
//! ```
//!
//! A panel defined `:at 'tab` is opened in tabs instead, one for each
//! value it is opened with, which its layout reads as `:arg`:
//!
//! ```lisp
//! (defpanel 'pr :at 'tab (fn (panel) (text (str "PR " (get panel :arg)))))
//! (def tab (open-panel-tab 'pr 12 :title "PR 12" :split 'right))
//! (panel-tab)    (panel-tabs)    (set-panel-tab-title tab "PR 12, merged")
//! (bind 'pr "m" "user.merge")    ; which looks at (panel-tab)
//! (close-panel-tab tab)
//! ```
//!
//! A tab has the keyboard while it is shown in the pane being edited. It
//! looks its keys up in its own tables, then in `panel-tab`'s, then in
//! `panel`'s, which every panel with the keyboard but a popup looks in
//! last: where `:` opens the command line (`workspace.command_line`).
//!
//! A panel is at the `'left` or `'right` of the editor, at the `'bottom`
//! of the window, as tall as what is in it, a `'popup` over the editor,
//! which a click beside it or escape puts away, `'full`, in place of
//! the editor, or `'status` or `'title`, in place of what the window's
//! status bar or title bar shows, which a bar's layout is told
//! (`Workspace::bar_vars`), or `'tab`, in tabs of the panes. Its layout is
//! written as in `panel.rs` and gets a `panel` with `:name`, `:file` (the
//! file being edited, or nil, always in a tab), `:root` and `:focused`; in
//! a tab, `:arg` and its number, `:tab`, too.
//!
//! What a panel shows beyond that is the program's own: values it keeps
//! with `def` and changes with `set!`, from the function it gives
//! `on-click` or from a command. Panels are drawn again whenever a program
//! has run, so they show the change.
//!
//! A panel that has the keyboard (`focus-panel`) looks its keys up in the
//! key table of its own name, or in those `:contexts` names: a list, or a
//! function that gives one, the first table to know a key deciding. When
//! the panel is put away the keyboard goes back to where it was.

use crate::commands::Args;
use crate::keymap::{KeySequence, Press, panel_key};
use crate::pane::Axis;
use crate::panel::{self, Click, InputSpec, Layouts, Node, Vars};
use crate::preview_images::PreviewImages;
use crate::script::{self, DrawCost};
use crate::workspace::Workspace;
use gpui::component::input::{InputEvent, InputState};
use gpui::prelude::*;
use gpui::*;
use med_lisp::{Arity, Error, ErrorKind, Interp, Value};
use med_vim::Key;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

/// The key table every panel in a tab looks its keys up in last, after its
/// own: for keys that leave the tab (`<C-w>l`), wherever it is.
pub(crate) const TAB_TABLE: &str = "panel-tab";

/// The key table every panel with the keyboard looks its keys up in last,
/// a tab's after `panel-tab`, but for a popup: for keys that are not the
/// panel's (`:`). While one of the panel's inputs has the keyboard, the
/// keys that type there are left to it.
pub(crate) const PANEL_TABLE: &str = "panel";

/// Where a panel is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum At {
    Left,
    Right,
    /// Across the window above the status bar, as tall as what is in it,
    /// under whatever else is up: a `Full` panel too.
    Bottom,
    /// Over the editor, until it is put away.
    Popup,
    /// In place of the editor and the sidebars.
    Full,
    /// In place of the status bar.
    Status,
    /// In place of what the title bar shows, at the top of the window.
    Title,
    /// In a tab of a pane, as many as are opened (`open-panel-tab`), each
    /// with a value of its own: never put up beside the editor.
    Tab,
}

impl At {
    /// Whether a panel there is drawn in place of one of the window's bars.
    pub fn is_bar(self) -> bool {
        matches!(self, At::Status | At::Title)
    }
}

/// The key tables a panel with the keyboard looks its keys up in.
#[derive(Clone)]
enum Contexts {
    /// The one of the panel's own name.
    Own,
    Named(Vec<String>),
    /// A function of no arguments that gives the names.
    Function(Value),
}

#[derive(Clone)]
pub struct UserPanel {
    pub name: SharedString,
    pub at: At,
    pub width: f32,
    contexts: Contexts,
}

#[derive(Default)]
pub struct UserPanels {
    /// In the order they were defined, which is the order they are drawn.
    panels: Vec<UserPanel>,
    /// The panels up in a window that has put none up or away of its own,
    /// as a new window: what `defpanel :shown` and the init file put up.
    shown: HashSet<SharedString>,
    /// The panels up in each window that has, by its workspace.
    windows: HashMap<EntityId, HashSet<SharedString>>,
    /// Every name that has been defined, so that `:shown true` puts a
    /// panel up when it is first defined and not each time the init file
    /// is run again.
    known: HashSet<SharedString>,
    /// Bars whose layout failed: the window's own bar is drawn in their
    /// place until they are given a layout again.
    failed: HashSet<SharedString>,
}

impl Global for UserPanels {}

impl UserPanels {
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.panels.iter().map(|panel| panel.name.as_ref())
    }

    /// The names of the panels up in the window of the workspace `ws`, or
    /// in a new window for `None`.
    fn up(&self, ws: Option<EntityId>) -> &HashSet<SharedString> {
        ws.and_then(|ws| self.windows.get(&ws))
            .unwrap_or(&self.shown)
    }

    /// The panels up in the window of `ws`, which can change them, and no
    /// other window.
    fn up_mut(&mut self, ws: EntityId) -> &mut HashSet<SharedString> {
        let new = &self.shown;
        self.windows.entry(ws).or_insert_with(|| new.clone())
    }

    /// The panels to draw now in the window of `ws`.
    pub fn shown(&self, ws: Option<EntityId>) -> impl Iterator<Item = &UserPanel> {
        let up = self.up(ws);
        // One that was up before it was made a panel for tabs is not.
        self.panels
            .iter()
            .filter(move |panel| panel.at != At::Tab && up.contains(&panel.name))
    }

    /// Where the panel `name` is drawn, if it is defined.
    pub fn at(&self, name: &str) -> Option<At> {
        self.panels
            .iter()
            .find(|panel| *panel.name == *name)
            .map(|panel| panel.at)
    }

    /// The panel to draw in place of a bar of the window: the last one put
    /// up there, unless its layout failed.
    pub fn bar(&self, at: At, ws: Option<EntityId>) -> Option<&SharedString> {
        self.shown(ws)
            .filter(|panel| panel.at == at)
            .last()
            .map(|panel| &panel.name)
            .filter(|name| !self.failed.contains(*name))
    }

    /// The layout of the bar `name` failed: draw the window's own instead.
    pub fn bar_failed(&mut self, name: &SharedString) {
        self.failed.insert(name.clone());
    }

    /// The panel `name` has a new layout, to be tried again.
    pub(crate) fn layout_changed(&mut self, name: &str) {
        self.failed.remove(name);
    }

    pub fn is_shown(&self, name: &str, ws: Option<EntityId>) -> bool {
        self.up(ws).contains(name)
    }

    /// Put a panel up in the window of `ws`; with `None`, in every window
    /// and every new one.
    pub fn show(&mut self, name: &SharedString, ws: Option<EntityId>) {
        match ws {
            Some(ws) => {
                self.up_mut(ws).insert(name.clone());
            }
            None => {
                self.shown.insert(name.clone());
                for up in self.windows.values_mut() {
                    up.insert(name.clone());
                }
            }
        }
    }

    /// Put a panel away, as [`Self::show`] puts it up.
    pub fn hide(&mut self, name: &str, ws: Option<EntityId>) {
        match ws {
            Some(ws) => {
                self.up_mut(ws).remove(name);
            }
            None => {
                self.shown.remove(name);
                for up in self.windows.values_mut() {
                    up.remove(name);
                }
            }
        }
    }

    /// Put every popup in the window of `ws` away. False if none was up.
    pub fn hide_popups(&mut self, ws: EntityId) -> bool {
        let popups: Vec<SharedString> = self
            .panels
            .iter()
            .filter(|panel| panel.at == At::Popup)
            .map(|panel| panel.name.clone())
            .collect();
        let up = self.up_mut(ws);
        let before = up.len();
        up.retain(|name| !popups.contains(name));
        up.len() != before
    }

    /// The window of `ws` is gone.
    pub(crate) fn forget_window(&mut self, ws: EntityId) {
        self.windows.remove(&ws);
    }

    /// Whether `context` is a key table of one of the panels: its name, or
    /// its name and a part after a dot (`plugins.installed`).
    pub fn has_context(&self, context: &str) -> bool {
        context == TAB_TABLE
            || context == PANEL_TABLE
            || self.names().any(|name| {
                context
                    .strip_prefix(name)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
            })
    }
}

pub fn init(cx: &mut App) {
    cx.set_global(UserPanels::default());
}

/// Forget the panels that were defined, as before the init file is run
/// again. Which ones were up is remembered for those it defines anew.
pub(crate) fn reset(cx: &mut App) {
    let panels = cx.global_mut::<UserPanels>();
    panels.panels.clear();
    panels.failed.clear();
    cx.global_mut::<Layouts>().clear();
}

fn failed(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Raised, message)
}

/// The panel that `value` names.
fn defined(value: &Value, cx: &App) -> Result<SharedString, Error> {
    let panels = cx.global::<UserPanels>();
    let name = panel::word(value).unwrap_or_default();
    match panels.panels.iter().find(|panel| *panel.name == name) {
        Some(panel) => Ok(panel.name.clone()),
        None => {
            let names: Vec<&str> = panels.names().collect();
            Err(failed(format!(
                "{value} is not a panel ({})",
                names.join(" ")
            )))
        }
    }
}

/// The panel `value` names, which is put up beside the editor: not one for
/// tabs, which has a view for each tab.
fn beside(value: &Value, cx: &App) -> Result<SharedString, Error> {
    let name = defined(value, cx)?;
    if cx.global::<UserPanels>().at(&name) == Some(At::Tab) {
        return Err(failed(format!(
            "{name} is a panel for tabs: open-panel-tab opens it"
        )));
    }
    Ok(name)
}

/// The panel `value` names, which is opened in tabs.
fn for_tabs(value: &Value, cx: &App) -> Result<SharedString, Error> {
    let name = defined(value, cx)?;
    if cx.global::<UserPanels>().at(&name) != Some(At::Tab) {
        return Err(failed(format!(
            "{name} is not a panel for tabs (defpanel :at 'tab)"
        )));
    }
    Ok(name)
}

/// Show or hide a panel: `shown` says which from how it is now.
fn set_shown(
    call: &mut med_lisp::Call<'_>,
    name: &Value,
    shown: fn(bool) -> bool,
) -> Result<Value, Error> {
    let cx = script::app(call)?;
    let name = beside(name, cx)?;
    let ws = script::origin_id(cx);
    let panels = cx.global_mut::<UserPanels>();
    let show = shown(panels.is_shown(&name, ws));
    if show {
        panels.show(&name, ws);
    } else {
        panels.hide(&name, ws);
    }
    // A panel that went away with the keyboard gives it back.
    script::in_workspace(cx, |workspace, window, cx| {
        workspace.panels_changed(window, cx);
    });
    cx.refresh_windows();
    Ok(Value::Bool(show))
}

/// The view of the panel `name`, in the window the program was started
/// from.
fn view_of(name: &SharedString, cx: &mut App) -> Result<Entity<PanelView>, Error> {
    script::in_workspace(cx, |workspace, _, cx| workspace.panel_view(name, cx))
        .ok_or_else(|| failed(format!("there is no window with the panel {name}")))
}

/// The view whose inputs `value` means: a panel beside the editor, by its
/// name, or a panel's tab, by its number.
fn view_with_inputs(value: &Value, cx: &mut App) -> Result<Entity<PanelView>, Error> {
    let Value::Int(id) = value else {
        let name = beside(value, cx)?;
        return view_of(&name, cx);
    };
    let id = *id;
    let view = script::in_workspace(cx, |workspace, _, _| {
        u64::try_from(id)
            .ok()
            .and_then(|id| workspace.panel_tab_view(id))
    });
    view.flatten()
        .ok_or_else(|| failed(format!("there is no tab of a panel numbered {id}")))
}

/// A panel's tab, as a program is told of it.
fn tab_record(tab: crate::workspace::PanelTabInfo) -> Value {
    crate::host::record([
        ("id", Value::from(tab.id as i64)),
        ("name", Value::from(tab.name.as_ref())),
        ("arg", tab.arg),
        ("title", Value::from(tab.title.as_ref())),
    ])
}

pub(crate) fn define_functions(interp: &mut Interp) {
    // (defpanel name options... function): options are :at ('left 'right
    // 'bottom 'popup 'full, 'status and 'title for the window's bars, and
    // 'tab for one opened in tabs with `open-panel-tab`),
    // :width, :shown to have it up from the start, and
    // :contexts, the key tables it looks its keys up in.
    interp.define_native("defpanel", Arity::at_least(2), |call, args| {
        let Some(name) = panel::word(&args[0]).filter(|name| !name.is_empty()) else {
            return Err(panel::wrong("defpanel", "a name", &args[0]));
        };
        let [options @ .., function] = &args[1..] else {
            unreachable!("defpanel takes at least two arguments");
        };
        if !panel::is_function(function) {
            return Err(panel::wrong("defpanel", "a function, last", function));
        }

        let (mut at, mut width, mut shown) = (At::Right, None, false);
        let mut contexts = Contexts::Own;
        for option in options.chunks(2) {
            let [Value::Keyword(key), value] = option else {
                return Err(failed(format!(
                    "defpanel: expected an option and its value, got {}",
                    option[0]
                )));
            };
            match &*key.name() {
                "at" => {
                    let places = [
                        ("left", At::Left),
                        ("right", At::Right),
                        ("bottom", At::Bottom),
                        ("popup", At::Popup),
                        ("full", At::Full),
                        ("status", At::Status),
                        ("title", At::Title),
                        ("tab", At::Tab),
                    ];
                    at = panel::choice("at", value, &places)?;
                }
                "width" => match panel::number("width", value)? {
                    width_given if width_given > 0. => width = Some(width_given),
                    _ => return Err(panel::wrong("width", "a width", value)),
                },
                "shown" => shown = value.is_truthy(),
                "contexts" => {
                    contexts = match value {
                        function if panel::is_function(function) => {
                            Contexts::Function(function.clone())
                        }
                        names => Contexts::Named(context_names(names)?),
                    }
                }
                other => {
                    return Err(failed(format!(
                        "{other} is not an option of defpanel (at width shown contexts)"
                    )));
                }
            }
        }
        let width = width.unwrap_or(if at == At::Popup { 480. } else { 260. });
        if at == At::Tab && shown {
            return Err(failed(format!(
                "defpanel: {name} is for tabs, which open-panel-tab opens, and is never shown"
            )));
        }

        if name == TAB_TABLE {
            return Err(failed(format!(
                "{name} is the table of keys of every panel in a tab, and no name for a panel"
            )));
        }
        if name == PANEL_TABLE {
            return Err(failed(format!(
                "{name} is the table of keys of every panel, and no name for a panel"
            )));
        }
        let cx = script::app(call)?;
        // Its keys would go to the buffers' table of that name.
        if cx.global::<crate::VimGlobal>().0.keymap.has_table(&name) {
            return Err(failed(format!(
                "{name} is a table of defkeys already, and no name for a panel"
            )));
        }
        let name = SharedString::from(name);
        let panel = UserPanel {
            name: name.clone(),
            at,
            width,
            contexts,
        };
        let panels = cx.global_mut::<UserPanels>();
        match panels.panels.iter_mut().find(|known| known.name == name) {
            Some(known) => *known = panel,
            None => panels.panels.push(panel),
        }
        // A bar is up once it is defined, unless it is put away.
        if panels.known.insert(name.clone()) && (shown || at.is_bar()) {
            panels.show(&name, None);
        }
        panels.layout_changed(&name);
        cx.global_mut::<Layouts>().set(&name, function.clone());
        cx.refresh_windows();
        script::note_owner(call, script::Thing::Panel(name.to_string()))?;
        Ok(Value::from(name.as_ref()))
    });

    // Each gives back whether the panel is up afterwards.
    interp.define_native("show-panel", 1, |call, args| {
        set_shown(call, &args[0], |_| true)
    });
    interp.define_native("hide-panel", 1, |call, args| {
        set_shown(call, &args[0], |_| false)
    });
    interp.define_native("toggle-panel", 1, |call, args| {
        set_shown(call, &args[0], |shown| !shown)
    });
    interp.define_native("panel-shown?", 1, |call, args| {
        set_shown(call, &args[0], |shown| shown)
    });

    // (focus-panel name): put the panel up and give it the keyboard, which
    // goes to its input if it has one.
    interp.define_native("focus-panel", 1, |call, args| {
        let cx = script::app(call)?;
        let name = beside(&args[0], cx)?;
        let ws = script::origin_id(cx);
        cx.global_mut::<UserPanels>().show(&name, ws);
        let focused = script::in_workspace(cx, |workspace, window, cx| {
            let view = workspace.panel_view(&name, cx);
            view.update(cx, |view, cx| view.take_focus(window, cx));
            cx.notify();
        });
        match focused {
            Some(()) => Ok(Value::Nil),
            None => Err(failed(format!("there is no window to show {name} in"))),
        }
    });

    // (panel-focused? name): whether the panel has the keyboard.
    interp.define_native("panel-focused?", 1, |call, args| {
        let cx = script::app(call)?;
        let name = beside(&args[0], cx)?;
        let focused = script::in_workspace(cx, |workspace, window, cx| {
            let view = workspace.panel_view(&name, cx);
            view.read(cx).has_focus(window, cx)
        });
        Ok(Value::Bool(focused.unwrap_or(false)))
    });

    // (open-panel-tab name [arg] [:title title] [:split 'right|'down]): go
    // to the tab of the panel `name` (one with `:at 'tab`) opened with
    // `arg`, or open one, in the pane being edited, or with :split (not nil)
    // in a pane split off from it. Its layout reads `arg` as `:arg`. The tab is
    // called `title`, or the panel's name. Gives the tab's number.
    interp.define_native("open-panel-tab", Arity::at_least(1), |call, args| {
        // An odd number after the name: the first is the value.
        let rest = &args[1..];
        let (arg, options) = match rest.len() % 2 {
            1 => (rest[0].clone(), &rest[1..]),
            _ => (Value::Nil, rest),
        };
        let (mut title, mut split) = (None, None);
        for option in options.chunks(2) {
            let [Value::Keyword(key), value] = option else {
                return Err(failed(format!(
                    "open-panel-tab: expected an option and its value, got {}",
                    option[0]
                )));
            };
            match &*key.name() {
                "title" => {
                    title = match value {
                        Value::Nil => None,
                        title => Some(SharedString::from(title.display())),
                    }
                }
                "split" => {
                    let ways = [("right", Axis::Row), ("down", Axis::Column)];
                    split = match value {
                        Value::Nil => None,
                        value => Some(panel::choice("split", value, &ways)?),
                    }
                }
                other => {
                    return Err(failed(format!(
                        "{other} is not an option of open-panel-tab (title split)"
                    )));
                }
            }
        }
        let cx = script::app(call)?;
        let name = for_tabs(&args[0], cx)?;
        let opened = script::in_workspace(cx, |workspace, window, cx| {
            workspace.open_panel_tab(name.clone(), arg, title, split, window, cx)
        });
        match opened {
            Some(id) => Ok(Value::from(id as i64)),
            None => Err(failed(format!("there is no window to open {name} in"))),
        }
    });

    // (close-panel-tab id): close the tab of a panel that `open-panel-tab`
    // gave the number of. False if there is no such tab.
    interp.define_native("close-panel-tab", 1, |call, args| {
        let id = args[0].as_int()?;
        let cx = script::app(call)?;
        let closed = script::in_workspace(cx, |workspace, window, cx| {
            u64::try_from(id).is_ok_and(|id| workspace.close_panel_tab(id, window, cx))
        });
        Ok(Value::Bool(closed.unwrap_or(false)))
    });

    // (panel-tab): the tab being edited, if it is a panel's, as
    // (:id :name :arg :title); nil if it is not. A command bound in a
    // panel's table finds out with it which tab the key was typed in.
    interp.define_native("panel-tab", 0, |call, _| {
        let cx = script::app(call)?;
        let tab = script::in_workspace(cx, |workspace, _, cx| workspace.active_panel_tab(cx));
        Ok(tab.flatten().map_or(Value::Nil, tab_record))
    });

    // (panel-tabs): every tab of a panel, in every pane from the top left,
    // shown or not, as `panel-tab` gives one.
    interp.define_native("panel-tabs", 0, |call, _| {
        let cx = script::app(call)?;
        let tabs = script::in_workspace(cx, |workspace, _, cx| workspace.panel_tabs(cx));
        Ok(Value::list(
            tabs.unwrap_or_default().into_iter().map(tab_record),
        ))
    });

    // (set-panel-tab-title id title): call the panel's tab numbered `id`
    // `title`, or after its panel for nil. False if there is no such tab.
    interp.define_native("set-panel-tab-title", 2, |call, args| {
        let id = args[0].as_int()?;
        let title = match &args[1] {
            Value::Nil => None,
            title => Some(SharedString::from(title.display())),
        };
        let cx = script::app(call)?;
        let set = script::in_workspace(cx, |workspace, window, cx| {
            u64::try_from(id).is_ok_and(|id| workspace.set_panel_tab_title(id, title, window, cx))
        });
        Ok(Value::Bool(set.unwrap_or(false)))
    });

    // (input-text panel input): what is typed in an input of the panel,
    // or of the panel's tab of that number.
    interp.define_native("input-text", 2, |call, args| {
        let cx = script::app(call)?;
        let Some(input) = panel::word(&args[1]) else {
            return Err(panel::wrong("input-text", "the name of an input", &args[1]));
        };
        let view = view_with_inputs(&args[0], cx)?;
        Ok(Value::from(view.read(cx).input_text(&input, cx)))
    });

    // (set-input panel input text): put text in an input of the panel, or
    // of the panel's tab of that number. This is not typing: the input's
    // `:on-change` is not called.
    interp.define_native("set-input", 3, |call, args| {
        let text = args[2].display();
        let cx = script::app(call)?;
        let Some(input) = panel::word(&args[1]) else {
            return Err(panel::wrong("set-input", "the name of an input", &args[1]));
        };
        let view = view_with_inputs(&args[0], cx)?;
        view.update(cx, |view, cx| view.set_input(input.into(), text, cx));
        Ok(Value::Nil)
    });
}

/// Key tables as a program names them: one name or a list of names.
fn context_names(value: &Value) -> Result<Vec<String>, Error> {
    let names = match value {
        Value::Pair(_) => value.to_vec()?,
        one => vec![one.clone()],
    };
    names
        .iter()
        .map(|name| {
            panel::word(name).ok_or_else(|| panel::wrong("contexts", "names of key tables", value))
        })
        .collect()
}

/// An input of a panel: the text in it, and what its layout last asked
/// to be told of.
struct InputSlot {
    state: Entity<InputState>,
    spec: InputSpec,
    _subscription: Subscription,
}

/// Where a list of a panel is scrolled to, and what its layout last asked
/// to have in view.
#[derive(Default)]
struct ListScroll {
    handle: UniformListScrollHandle,
    reveal: Option<usize>,
    top: Option<usize>,
}

/// The view of one panel, inside a workspace.
pub struct PanelView {
    pub(crate) name: SharedString,
    workspace: WeakEntity<Workspace>,
    focus_handle: FocusHandle,
    /// A key sequence in progress (`g` of `gg`).
    keys: KeySequence,
    inputs: HashMap<SharedString, InputSlot>,
    /// Text a program put in an input, until the input is drawn.
    pending_text: HashMap<SharedString, String>,
    /// The lists, in the order the layout has them.
    lists: RefCell<Vec<ListScroll>>,
    /// The keyboard was given to the panel, and goes on to its input once
    /// that is drawn.
    wants_input: bool,
    /// Where the keyboard was when the panel took it.
    return_to: Option<FocusHandle>,
    /// What a panel in a tab is of its own, `None` for one beside the
    /// editor.
    tab: Option<PanelTab>,
    /// The input that had the keyboard when keys that wait for more were
    /// typed, to have it back once they are done.
    typing_in: Option<FocusHandle>,
    /// Where its images come from: relative paths are from the project's
    /// folder. Made when first drawn, and again if the folder changes.
    sources: Option<Arc<PreviewImages>>,
    /// The pictures it has loaded, its own: they go when it goes.
    images: Entity<RetainAllImageCache>,
    /// Files whose pictures changed on disk, to be dropped from `images`
    /// the next time it is drawn (that takes the window).
    stale_images: Vec<PathBuf>,
    /// The node the pointer went down on to drag it, and where the
    /// pointer was the last time the drag was told.
    drag: Option<(usize, Point<Pixels>)>,
}

/// What one tab of a panel for tabs has that another of the same panel
/// does not.
pub(crate) struct PanelTab {
    /// The value it was opened with, which its layout reads as `:arg`:
    /// with its panel's name, what tells one tab from another.
    pub arg: Value,
    pub title: SharedString,
}

impl PanelView {
    pub fn new(
        name: SharedString,
        workspace: WeakEntity<Workspace>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            name,
            workspace,
            focus_handle: cx.focus_handle(),
            keys: KeySequence::default(),
            inputs: HashMap::new(),
            pending_text: HashMap::new(),
            lists: RefCell::default(),
            wants_input: false,
            return_to: None,
            tab: None,
            typing_in: None,
            sources: None,
            images: RetainAllImageCache::new(cx),
            stale_images: Vec::new(),
            drag: None,
        }
    }

    /// The view of a tab of the panel `name`, opened with `arg`.
    pub(crate) fn tab(
        name: SharedString,
        arg: Value,
        title: SharedString,
        workspace: WeakEntity<Workspace>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            tab: Some(PanelTab { arg, title }),
            ..Self::new(name, workspace, cx)
        }
    }

    pub(crate) fn name(&self) -> &SharedString {
        &self.name
    }

    /// What it has as a tab, if it is one.
    pub(crate) fn panel_tab(&self) -> Option<&PanelTab> {
        self.tab.as_ref()
    }

    pub(crate) fn set_title(&mut self, title: SharedString) {
        if let Some(tab) = &mut self.tab {
            tab.title = title;
        }
    }

    pub(crate) fn focus_handle(&self) -> &FocusHandle {
        &self.focus_handle
    }

    /// Whether `handle` is the panel's or one of its inputs'.
    pub(crate) fn owns(&self, handle: &FocusHandle, cx: &App) -> bool {
        self.focus_handle == *handle
            || self
                .inputs
                .values()
                .any(|slot| slot.state.focus_handle(cx) == *handle)
    }

    pub(crate) fn has_focus(&self, window: &Window, cx: &App) -> bool {
        window
            .focused(cx)
            .is_some_and(|focused| self.owns(&focused, cx))
    }

    /// Take the keyboard, remembering where it was.
    pub(crate) fn take_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_focus(window, cx) {
            self.return_to = window.focused(cx);
        }
        self.focus_handle.focus(window, cx);
        self.wants_input = true;
        if !self.keys.is_empty() {
            self.keys.clear();
            self.report_pending(Value::Nil, window, cx);
        }
        cx.notify();
    }

    /// Give a tab the keyboard, which goes on to its input if it has one,
    /// unless it has it already.
    pub(crate) fn focus_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_focus(window, cx) {
            return;
        }
        self.focus_handle.focus(window, cx);
        self.wants_input = true;
        cx.notify();
    }

    /// Where the keyboard was before the panel took it, to give it back.
    pub(crate) fn take_return(&mut self) -> Option<FocusHandle> {
        self.wants_input = false;
        self.return_to.take()
    }

    /// The input `name`, once it has been drawn.
    pub(crate) fn input(&self, name: &str) -> Option<&Entity<InputState>> {
        self.inputs.get(name).map(|slot| &slot.state)
    }

    fn input_text(&self, name: &str, cx: &App) -> String {
        match (self.pending_text.get(name), self.inputs.get(name)) {
            (Some(text), _) => text.clone(),
            (None, Some(slot)) => slot.state.read(cx).value().to_string(),
            (None, None) => String::new(),
        }
    }

    /// Put `text` in the input `name`, now or when it is first drawn.
    fn set_input(&mut self, name: SharedString, text: String, cx: &mut Context<Self>) {
        self.pending_text.insert(name, text);
        cx.notify();
    }

    /// Where the panel's list number `index` is scrolled to, moved to what
    /// the layout wants in view if that is not what it wanted last time.
    pub(crate) fn list_scroll(
        &self,
        index: usize,
        reveal: Option<usize>,
        top: Option<usize>,
    ) -> UniformListScrollHandle {
        let mut lists = self.lists.borrow_mut();
        if lists.len() <= index {
            lists.resize_with(index + 1, ListScroll::default);
        }
        let list = &mut lists[index];
        if list.top != top {
            list.top = top;
            if let Some(row) = top {
                list.handle.scroll_to_item_strict(row, ScrollStrategy::Top);
            }
        }
        if list.reveal != reveal {
            list.reveal = reveal;
            if let Some(row) = reveal {
                list.handle.scroll_to_item(row, ScrollStrategy::Center);
            }
        }
        list.handle.clone()
    }

    /// Have an input for each one the layout describes: made when first
    /// seen, kept while it is there, with what it is to tell the program.
    fn sync_inputs(&mut self, node: &Node, window: &mut Window, cx: &mut Context<Self>) {
        let mut specs = Vec::new();
        node.inputs(&mut specs);
        self.inputs
            .retain(|name, _| specs.iter().any(|spec| spec.name == *name));
        for spec in &specs {
            match self.inputs.get_mut(&spec.name) {
                Some(slot) => {
                    if slot.spec.placeholder != spec.placeholder {
                        let placeholder = spec.placeholder.clone();
                        slot.state.update(cx, |input, cx| {
                            input.set_placeholder(placeholder, window, cx);
                        });
                    }
                    slot.spec = (*spec).clone();
                }
                None => {
                    let placeholder = spec.placeholder.clone();
                    let state = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
                    let name = spec.name.clone();
                    let subscription = cx.subscribe_in(
                        &state,
                        window,
                        move |view, _, event: &InputEvent, window, cx| {
                            let Some(slot) = view.inputs.get(&name) else {
                                return;
                            };
                            let function = match event {
                                InputEvent::Change => slot.spec.on_change.clone(),
                                InputEvent::PressEnter { .. } => slot.spec.on_submit.clone(),
                                _ => None,
                            };
                            let Some(function) = function else {
                                return;
                            };
                            // The function is called once the panel is
                            // done with what it is doing, and is told
                            // what the input says then: a program may
                            // have put other text in it meanwhile.
                            let (panel, name) = (cx.weak_entity(), name.clone());
                            let text = move |cx: &App| {
                                let text = panel.upgrade()?.read(cx).input_text(&name, cx);
                                Some(vec![Value::from(text)])
                            };
                            view.workspace
                                .update(cx, |_, cx| {
                                    script::call_from_with(function, text, window, cx)
                                })
                                .ok();
                        },
                    );
                    let slot = InputSlot {
                        state,
                        spec: (*spec).clone(),
                        _subscription: subscription,
                    };
                    self.inputs.insert(spec.name.clone(), slot);
                }
            }
            if let Some(text) = self.pending_text.remove(&spec.name) {
                let state = self.inputs[&spec.name].state.clone();
                if state.read(cx).value() != text {
                    state.update(cx, |input, cx| input.set_value(text, window, cx));
                }
            }
        }
        // Text for an input that is not there has nowhere to go.
        self.pending_text.clear();

        if self.wants_input {
            self.wants_input = false;
            if let Some(spec) = specs.first()
                && self.focus_handle.is_focused(window)
            {
                let state = self.inputs[&spec.name].state.clone();
                state.update(cx, |input, cx| input.focus(window, cx));
            }
        }
    }

    /// The key tables to look `key` up in, the first to know it deciding.
    /// A key that types in the input that has the keyboard is not looked
    /// up in the tables every panel shares, but for one that goes on with
    /// keys typed already (`l` of `<C-w>l`).
    fn contexts(&self, key: &Key, window: &Window, cx: &mut Context<Self>) -> Vec<String> {
        let own = || vec![self.name.to_string()];
        let panels = cx.global::<UserPanels>();
        let panel = panels.panels.iter().find(|panel| panel.name == self.name);
        let popup = panel.is_some_and(|panel| panel.at == At::Popup);
        let contexts = panel.map(|panel| panel.contexts.clone());
        let mut contexts = match contexts {
            None | Some(Contexts::Own) => own(),
            Some(Contexts::Named(names)) => names,
            // A function that fails leaves the panel with its own table.
            Some(Contexts::Function(function)) => {
                script::call_to_draw(&function, &[], &mut DrawCost::default(), cx)
                    .and_then(|names| context_names(&names))
                    .unwrap_or_else(|_| own())
            }
        };
        let typing = matches!(key, Key::Char(_))
            && self.keys.is_empty()
            && !self.focus_handle.is_focused(window)
            && self.has_focus(window, cx);
        if typing {
            return contexts;
        }
        if self.tab.is_some() {
            contexts.push(TAB_TABLE.to_string());
        }
        if !popup {
            contexts.push(PANEL_TABLE.to_string());
        }
        contexts
    }

    /// A key on its way to the panel or to one of its inputs: the panel's
    /// tables get to see it first.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = panel_key(&event.keystroke) else {
            return;
        };
        let contexts = self.contexts(&key, window, cx);
        let contexts: Vec<&str> = contexts.iter().map(String::as_str).collect();
        let was_pending = !self.keys.is_empty();
        let press = self.keys.press(key, &contexts, cx);
        // Keys that wait for more (`<C-w>`) take the keyboard from the
        // input until they are done: with an input method on, macOS hands
        // a letter to the input that has the keyboard before any table
        // sees it, so the `h` of `<C-w>h` would be typed there.
        if press == Press::Pending {
            if let Some(input) = self.focused_input(window, cx) {
                self.typing_in = Some(input);
                self.focus_handle.focus(window, cx);
            }
        } else if let Some(input) = self.typing_in.take() {
            // Before the command runs, which may move the keyboard on.
            input.focus(window, cx);
        }
        // What the keys typed so far wait for, when that has changed.
        if press == Press::Pending {
            // The tables that can have bindings: a panel's own.
            let panels = cx.global::<UserPanels>();
            let tables: Vec<&str> = contexts
                .iter()
                .copied()
                .filter(|table| panels.has_context(table))
                .collect();
            let keys = self.keys.display();
            let pending = script::pending_value(&tables, &keys, &keys, None);
            self.report_pending(pending, window, cx);
        } else if was_pending {
            self.report_pending(Value::Nil, window, cx);
        }
        match press {
            // Not ours: let it travel on, to an input or out of the panel.
            Press::Unbound => return,
            Press::Pending => {}
            Press::Command(name) => {
                // Once the panel is done with the key: the command may
                // want to look at the panel.
                let workspace = self.workspace.clone();
                window.defer(cx, move |window, cx| {
                    workspace
                        .update(cx, |workspace, cx| {
                            workspace.message = None;
                            workspace.run_command(&name, &Args::default(), window, cx);
                        })
                        .ok();
                });
            }
        }
        cx.stop_propagation();
    }

    /// The input of the panel that has the keyboard, if one has.
    fn focused_input(&self, window: &Window, cx: &App) -> Option<FocusHandle> {
        self.inputs
            .values()
            .map(|slot| slot.state.focus_handle(cx))
            .find(|handle| handle.is_focused(window))
    }

    /// Tell the programs that asked what the keys typed so far wait for,
    /// once the panel is done with the key.
    fn report_pending(&self, pending: Value, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = self.workspace.clone();
        window.defer(cx, move |window, cx| {
            workspace
                .update(cx, |_, cx| script::keys_pending(pending, window, cx))
                .ok();
        });
    }

    /// Call a function of the panel's program.
    fn call(
        &mut self,
        function: Value,
        args: Vec<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.workspace
            .update(cx, |_, cx| script::call_from(function, args, window, cx))
            .ok();
    }

    /// The workspace the panel is in.
    pub(crate) fn workspace(&self) -> WeakEntity<Workspace> {
        self.workspace.clone()
    }

    /// What GPUI draws for an image's `src`.
    pub(crate) fn image_source(&self, src: &SharedUri) -> ImageSource {
        match &self.sources {
            Some(sources) => sources.source(src),
            None => src.clone().into(),
        }
    }

    /// Where its images come from, once it has been drawn.
    pub(crate) fn sources(&self) -> Option<&Arc<PreviewImages>> {
        self.sources.as_ref()
    }

    /// The pictures it has loaded.
    #[cfg(test)]
    pub(crate) fn image_cache(&self) -> &Entity<RetainAllImageCache> {
        &self.images
    }

    /// Files on disk changed: the pictures of those it shows are read
    /// again.
    pub(crate) fn forget_changed_images(&mut self, cx: &mut Context<Self>) {
        let Some(sources) = &self.sources else {
            return;
        };
        let changed = sources.changed_files();
        if !changed.is_empty() {
            self.stale_images.extend(changed);
            cx.notify();
        }
    }

    /// Have the images' relative paths be from the project's folder, as
    /// it is now.
    fn sync_sources(&mut self, cx: &App) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let root = workspace.read(cx).root();
        if self
            .sources
            .as_ref()
            .is_none_or(|sources| sources.dir() != root)
        {
            self.sources = Some(PreviewImages::from_dir(root.to_path_buf()));
        }
    }

    /// A node was clicked.
    pub(crate) fn click(&mut self, action: &Click, window: &mut Window, cx: &mut Context<Self>) {
        match action.clone() {
            Click::Command(name) => {
                let run = |workspace: &mut Workspace, cx: &mut Context<Workspace>| {
                    workspace.run_command(&name, &Args::default(), window, cx)
                };
                self.workspace.update(cx, run).ok();
            }
            Click::Function(function) => self.call(function, Vec::new(), window, cx),
        }
    }

    /// The pointer went down on node `id`, which can be dragged.
    pub(crate) fn start_drag(&mut self, id: usize, at: Point<Pixels>) {
        self.drag = Some((id, at));
    }

    /// How far the pointer moved since the drag of node `id` was last
    /// told, if it is being dragged. A move with the button up ends it.
    pub(crate) fn drag_to(&mut self, id: usize, event: &MouseMoveEvent) -> Option<Point<Pixels>> {
        if !event.dragging() {
            self.drag = None;
            return None;
        }
        let (_, from) = self.drag.as_mut().filter(|(dragged, _)| *dragged == id)?;
        let delta = event.position - *from;
        *from = event.position;
        Some(delta)
    }

    /// A node was scrolled or dragged by `delta`: its function is told
    /// `(dx dy)` in pixels.
    pub(crate) fn moved(
        &mut self,
        function: &Value,
        delta: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if delta.x == px(0.) && delta.y == px(0.) {
            return;
        }
        let args = vec![
            Value::Float(f32::from(delta.x) as f64),
            Value::Float(f32::from(delta.y) as f64),
        ];
        self.call(function.clone(), args, window, cx);
    }

    /// What a layout can draw from: `:name`, `:file`, `:root` and
    /// `:focused`; in a tab, `:arg` and `:tab` too, and no `:file`.
    fn vars(&self, window: &Window, cx: &Context<Self>) -> Vars {
        let read = |workspace: &Workspace, cx: &App| {
            let file = workspace
                .active_editor()
                .and_then(|editor| editor.read(cx).path.clone());
            (file, workspace.root().to_path_buf())
        };
        let (file, root) = self.workspace.read_with(cx, read).ok().unzip();
        // A tab is no file's: what it shows is its own.
        let file = file.flatten().filter(|_| self.tab.is_none());
        let path = |path: std::path::PathBuf| Value::from(path.display().to_string());
        let vars = Vars::default()
            .set("name", self.name.as_ref())
            .set("file", file.map_or(Value::Nil, path))
            .set("root", root.map_or(Value::Nil, path))
            .set("focused", self.has_focus(window, cx));
        if let Some(tab) = &self.tab {
            return vars
                .set("arg", tab.arg.clone())
                .set("tab", cx.entity_id().as_u64() as i64);
        }
        // A bar is told what the window's own would show.
        if !cx
            .global::<UserPanels>()
            .at(&self.name)
            .is_some_and(At::is_bar)
        {
            return vars;
        }
        let bar = |workspace: &Workspace, cx: &App| workspace.bar_vars(cx);
        match self.workspace.read_with(cx, bar) {
            Ok(more) => more
                .into_iter()
                .fold(vars, |vars, (name, value)| vars.set(name, value)),
            Err(_) => vars,
        }
    }
}

impl Render for PanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vars = self.vars(window, cx);
        let name = self.name.clone();
        self.sync_sources(cx);
        for path in std::mem::take(&mut self.stale_images) {
            let resource = Resource::Path(path.into());
            self.images
                .update(cx, |images, cx| images.remove(&resource, window, cx));
        }
        let body = match panel::layout(&name, vars, cx) {
            Ok(node) => {
                self.sync_inputs(&node, window, cx);
                panel::draw(&node, self, cx)
            }
            Err(error) => {
                // A bar that fails gives way to the window's own, which
                // says why: without it the command line could not be seen.
                if cx.global::<UserPanels>().at(&name).is_some_and(At::is_bar) {
                    cx.global_mut::<UserPanels>().bar_failed(&name);
                    let message = format!("{name}: {error}");
                    self.workspace
                        .update(cx, |workspace, cx| workspace.set_message(message, cx))
                        .ok();
                }
                panel::problem(&error, cx)
            }
        };
        div()
            .id(name)
            .size_full()
            .track_focus(&self.focus_handle)
            .key_context("Panel")
            // A click leaves the keyboard where it is: a program gives it
            // to the panel, with `focus-panel`. (An input is clicked into
            // all the same: it sees the click before this does.)
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .capture_key_down(cx.listener(Self::on_key_down))
            // Every picture in it, Markdown's too, is the panel's own.
            .child(image_cache(self.images.clone()).size_full().child(body))
    }
}
