//! The `plugin.*` commands: what installs, updates and takes away the
//! plugins `use` names.

use super::lock::{self, Entry};
use super::spec;
use super::store::{self, Fetched, Job};
use crate::commands::{Args, Commands, Handler};
use crate::script::Script;
use crate::workspace::Workspace;
use gpui::{App, AppContext as _, Context, Global, Window};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The scratch tab what is to be installed is listed in.
pub(crate) const TAB: &str = "plugins";

pub(crate) fn register(commands: &mut Commands) {
    commands.register(
        "plugin.install",
        "Install the plugins use names that are not installed (or the one named): first list the commits they would be at, then :plugin.install! installs those",
        Handler::Workspace(install),
    );
}

/// What `plugin.install` is doing, and what it showed last.
#[derive(Default)]
struct Installs {
    /// Set while repositories are being fetched: one fetch at a time, as
    /// two would get in each other's way in the same clone.
    running: Arc<AtomicBool>,
    /// The commits listed for installing: what `plugin.install!`
    /// installs, even if a branch has moved since.
    shown: Vec<Fetched>,
}

impl Global for Installs {}

/// A plugin to install, and whether the user is to see it first.
struct Wanted {
    job: Job,
    /// Not installed before, or for another ref.
    new: bool,
}

/// The lockfile of the configuration the init file is in.
pub(crate) fn lock_path(cx: &App) -> Result<PathBuf, String> {
    crate::script::config_dir(cx)
        .map(|dir| lock::path_in(&dir))
        .ok_or_else(|| "There is no configuration directory: set MED_CONFIG_DIR".to_string())
}

fn install(ws: &mut Workspace, args: &Args, window: &mut Window, cx: &mut Context<Workspace>) {
    match wanted(args.arg.trim(), cx) {
        Ok(wanted) => fetch(ws, wanted, args.bang, window, cx),
        Err(message) => ws.set_message(message, cx),
    }
}

/// The plugins from repositories the init file used that are not
/// installed as it says, or only the one called `name`.
fn wanted(name: &str, cx: &App) -> Result<Vec<Wanted>, String> {
    let store = cx
        .global::<crate::Settings>()
        .plugins_dir
        .clone()
        .ok_or("There is nowhere to keep plugins: med has no state directory")?;
    let lock = lock::read(&lock_path(cx)?)?;
    let github = store::github_url(cx);
    let mut seen = HashSet::new();
    let mut named = false;
    let mut wanted = Vec::new();
    for plugin in &cx.global::<Script>().plugins {
        if !name.is_empty() && plugin.name != name && plugin.source != name {
            continue;
        }
        named = true;
        let (Some(url), Some(repo_dir)) = (
            store::url(&plugin.kind, &github),
            store::repo_dir(&store, &plugin.kind),
        ) else {
            continue;
        };
        if !seen.insert((plugin.source.clone(), plugin.path.clone())) {
            continue;
        }
        let (sha, new) = match lock.get(&plugin.source, plugin.path.as_deref()) {
            Some(entry) if entry.git_ref == plugin.git_ref => {
                let entry_file = plugin.entry_file.as_deref();
                if store::checked_out(&repo_dir, &entry.sha, plugin.path.as_deref(), entry_file) {
                    continue;
                }
                // Installed elsewhere, as the lockfile says: only the
                // files are missing here.
                (Some(entry.sha.clone()), false)
            }
            _ => (None, true),
        };
        wanted.push(Wanted {
            job: Job {
                source: plugin.source.clone(),
                kind: plugin.kind.clone(),
                url,
                repo_dir,
                git_ref: plugin.git_ref.clone(),
                path: plugin.path.clone(),
                entry: plugin
                    .entry_file
                    .clone()
                    .unwrap_or_else(|| "init.mlisp".to_string()),
                sha,
            },
            new,
        });
    }
    if wanted.is_empty() {
        return Err(match (name.is_empty(), named) {
            (true, _) => "Every plugin from a repository is installed".to_string(),
            (false, false) => format!("The init file uses no plugin {name}"),
            (false, true) => format!("{name} is installed"),
        });
    }
    Ok(wanted)
}

/// Fetch what is `wanted`, off the main thread. Plugins not installed
/// before are only listed, for `plugin.install!` to install, unless
/// `confirmed`.
fn fetch(
    ws: &mut Workspace,
    mut wanted: Vec<Wanted>,
    confirmed: bool,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let installs = cx.default_global::<Installs>();
    if installs.running.load(Ordering::SeqCst) {
        ws.set_message("Plugins are being fetched already", cx);
        return;
    }
    let only_listed = !confirmed && wanted.iter().any(|wanted| wanted.new);
    let mut unlisted = Vec::new();
    if !only_listed {
        // What was listed is what is installed, even if a branch has
        // moved since; and once something was listed, nothing new that
        // was not is installed unseen.
        let listed_any = !installs.shown.is_empty();
        wanted.retain_mut(|wanted| {
            let job = &mut wanted.job;
            if job.sha.is_some() {
                return true;
            }
            let shown = installs.shown.iter().find(|shown| {
                shown.job.source == job.source
                    && shown.job.path == job.path
                    && shown.job.git_ref == job.git_ref
            });
            job.sha = shown.map(|shown| shown.sha.clone());
            if listed_any && job.sha.is_none() {
                unlisted.push(job.source.clone());
                return false;
            }
            true
        });
    }
    if wanted.is_empty() {
        ws.set_message(
            format!(
                "{} was not listed: :plugin.install to list it first",
                unlisted.join(" ")
            ),
            cx,
        );
        return;
    }
    installs.running.store(true, Ordering::SeqCst);
    // Not before what was fetched is written down: until then, what was
    // listed is not yet what is shown.
    let done = Done(installs.running.clone());
    let sources: Vec<&str> = wanted.iter().map(|w| w.job.source.as_str()).collect();
    ws.set_message(format!("Fetching {}", sources.join(" ")), cx);
    let jobs: Vec<Job> = wanted.into_iter().map(|wanted| wanted.job).collect();
    let fetched = cx.background_spawn(async move {
        jobs.into_iter()
            .map(|job| job.fetch(!only_listed))
            .collect::<Vec<Result<Fetched, String>>>()
    });
    cx.spawn_in(window, async move |this, cx| {
        let fetched = fetched.await;
        this.update_in(cx, |ws, window, cx| {
            if only_listed {
                list(ws, fetched, window, cx);
            } else {
                installed(ws, fetched, unlisted, cx);
            }
        })
        .ok();
        drop(done);
    })
    .detach();
}

/// Lets the next fetch start when this one is done, however it ends.
struct Done(Arc<AtomicBool>);

impl Drop for Done {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// A plugin's name, as its entry file's `module` form gives it, or else
/// its directory's or repository's.
fn name_of(fetched: &Fetched) -> String {
    match med_lisp::Header::read(&fetched.entry_text) {
        Ok(Some(header)) => header.name.name().to_string(),
        _ => spec::plain_name(
            &fetched.job.kind,
            fetched.job.path.as_deref().map(std::path::Path::new),
        ),
    }
}

/// How a plugin is named in what is said: its source, and the path in it.
fn described(job: &Job) -> String {
    match &job.path {
        Some(path) => format!("{} :path {path}", job.source),
        None => job.source.clone(),
    }
}

/// List what was fetched, for the user to read before it is installed.
fn list(
    ws: &mut Workspace,
    fetched: Vec<Result<Fetched, String>>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let mut text = String::from(
        "; These plugins are not installed, or not at the ref use gives.\n\
         ; Their code can do anything the init file can: :plugin.install!\n\
         ; installs them at the commits below.\n\n",
    );
    let mut shown = Vec::new();
    let mut failed = Vec::new();
    for fetched in fetched {
        match fetched {
            Ok(fetched) => {
                text.push_str(&format!(
                    "{}\n  {}\n  {} at {}\n\n",
                    name_of(&fetched),
                    described(&fetched.job),
                    fetched
                        .job
                        .git_ref
                        .as_deref()
                        .unwrap_or("the default branch"),
                    fetched.sha,
                ));
                shown.push(fetched);
            }
            Err(error) => failed.push(error),
        }
    }
    for error in &failed {
        text.push_str(&format!("; {error}\n"));
    }
    let message = match (shown.len(), failed.last()) {
        (0, Some(error)) => error.clone(),
        (_, Some(error)) => format!("{error}; the others are listed: :plugin.install! to install"),
        (_, None) => "Listed what would be installed: :plugin.install! to install it".to_string(),
    };
    cx.default_global::<Installs>().shown = shown;
    ws.open_scratch(TAB, Some(&text), None, window, cx);
    ws.set_message(message, cx);
}

/// Write what was installed in the lockfile, and run the init file again
/// to load it.
fn installed(
    ws: &mut Workspace,
    fetched: Vec<Result<Fetched, String>>,
    unlisted: Vec<String>,
    cx: &mut Context<Workspace>,
) {
    cx.default_global::<Installs>().shown.clear();
    let mut names = Vec::new();
    let mut failed = Vec::new();
    let mut entries = Vec::new();
    for fetched in fetched {
        match fetched {
            Ok(fetched) => {
                let name = name_of(&fetched);
                names.push(name.clone());
                entries.push(Entry {
                    name,
                    source: fetched.job.source,
                    path: fetched.job.path,
                    git_ref: fetched.job.git_ref,
                    sha: fetched.sha,
                });
            }
            Err(error) => failed.push(error),
        }
    }
    if !entries.is_empty() {
        let written = lock_path(cx).and_then(|path| {
            let mut lock = lock::read(&path)?;
            for entry in entries {
                lock.set(entry);
            }
            lock::write(&path, &lock)
        });
        if let Err(error) = written {
            ws.set_message(error, cx);
            return;
        }
    }
    let mut message = Vec::new();
    if !names.is_empty() {
        message.push(format!("Installed {}", names.join(" ")));
    }
    message.extend(failed);
    if !unlisted.is_empty() {
        message.push(format!(
            "{} was not listed: :plugin.install to list it first",
            unlisted.join(" ")
        ));
    }
    let message = message.join("; ");
    if names.is_empty() {
        ws.set_message(message, cx);
        return;
    }
    // Not while this workspace is being updated: running the init file
    // tells every window.
    cx.defer(move |cx| crate::workspace::reload_init_after(Some(message), cx));
}
