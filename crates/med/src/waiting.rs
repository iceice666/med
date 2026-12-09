//! `med -w`: what another `med` sent is watched until it is closed, for
//! that `med` to exit then, and git, say, to read what was written.

use crate::editor::Editor;
use crate::workspace::Workspace;
use futures::channel::oneshot;
use gpui::{AnyWindowHandle, App, Entity, Global, Subscription, WeakEntity};
use std::path::PathBuf;

/// What a `med -w` waits on.
struct Waiter {
    window: AnyWindowHandle,
    workspace: WeakEntity<Workspace>,
    /// The files it opened, and the tab of what it read from stdin; none
    /// for the window itself.
    paths: Vec<PathBuf>,
    text: Option<WeakEntity<Editor>>,
    done: oneshot::Sender<()>,
    /// Looked at again as the workspace changes.
    _changed: Subscription,
}

#[derive(Default)]
struct Waiters(Vec<Waiter>);

impl Global for Waiters {}

/// Wait until no tab of `workspace` has one of `paths` open, nor is
/// `text`'s, or with neither, until its window is closed. The receiver is
/// answered then, or dropped when med quits.
pub fn until_closed(
    window: AnyWindowHandle,
    workspace: &Entity<Workspace>,
    paths: Vec<PathBuf>,
    text: Option<WeakEntity<Editor>>,
    cx: &mut App,
) -> oneshot::Receiver<()> {
    if !cx.has_global::<Waiters>() {
        cx.set_global(Waiters::default());
        cx.on_window_closed(|cx, _| check(cx)).detach();
    }
    let (done, closed) = oneshot::channel();
    // A tab closed, or another file opened in its place: deferred, as it
    // is said while the workspace is being changed.
    let changed = cx.observe(workspace, |_, cx| cx.defer(check));
    cx.global_mut::<Waiters>().0.push(Waiter {
        window,
        workspace: workspace.downgrade(),
        paths,
        text,
        done,
        _changed: changed,
    });
    // `-c wq` may have closed it already.
    check(cx);
    closed
}

/// Answer the waiters whose files, or window, are closed.
fn check(cx: &mut App) {
    if cx
        .try_global::<Waiters>()
        .is_none_or(|waiters| waiters.0.is_empty())
    {
        return;
    }
    let waiters = std::mem::take(&mut cx.global_mut::<Waiters>().0);
    let windows = cx.windows();
    let (done, waiting): (Vec<_>, Vec<_>) = waiters
        .into_iter()
        .partition(|waiter| closed(waiter, &windows, cx));
    cx.global_mut::<Waiters>().0.extend(waiting);
    for waiter in done {
        waiter.done.send(()).ok();
    }
}

fn closed(waiter: &Waiter, windows: &[AnyWindowHandle], cx: &App) -> bool {
    let Some(workspace) = waiter.workspace.upgrade() else {
        return true;
    };
    if !windows.contains(&waiter.window) {
        return true;
    }
    if waiter.paths.is_empty() && waiter.text.is_none() {
        return false;
    }
    let workspace = workspace.read(cx);
    let text_open = waiter
        .text
        .as_ref()
        .is_some_and(|text| workspace.has_editor(text));
    !text_open && !workspace.has_tab_of(&waiter.paths, cx)
}
