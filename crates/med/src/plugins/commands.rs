//! The `plugin.*` commands: what installs, updates and takes away the
//! plugins `use` names.

use super::Plugin;
use super::lock::{self, Entry, Lock};
use super::spec::{self, Kind};
use super::state::{self, State};
use super::store::{self, Fetched, Job};
use crate::cli::Asked;
use crate::commands::{Args, Commands, Handler};
use crate::script::Script;
use crate::workspace::Workspace;
use gpui::{App, AppContext as _, Context, Global, Window};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) mod shell;

/// The scratch tab what is to be installed or updated is listed in.
pub(crate) const TAB: &str = "plugins";

pub(crate) fn register(commands: &mut Commands) {
    let commands_here: [(&str, &str, WorkspaceCommand); 10] = [
        (
            "plugin.install",
            "Install the plugins use names that are not installed (or the one named): first list the commits they would be at, then :plugin.install! installs those",
            install,
        ),
        (
            "plugin.sync",
            "Make the plugins installed here what the lockfile and use say: check out what is missing, and change those use asks another ref of",
            sync,
        ),
        (
            "plugin.update",
            "List what changed in the plugins from repositories (or the one named) since they were installed; :plugin.update! then changes to those commits",
            update,
        ),
        (
            "plugin.rollback",
            "Put the plugin named back at the commit it was at before, or else those the last :plugin.update! changed",
            rollback,
        ),
        (
            "plugin.enable",
            "Load the plugin named again, turned off with :plugin.disable",
            enable,
        ),
        (
            "plugin.disable",
            "Stop loading the plugin named, on this computer, leaving the init file as it is",
            disable,
        ),
        (
            "plugin.remove",
            "Take the plugin named out of the lockfile and delete its files; its use is left in the init file",
            remove,
        ),
        (
            "plugin.clean",
            "Take what no use names out of the lockfile, and delete the files of commits no plugin is at",
            clean,
        ),
        (
            "plugin.check",
            "List what is wrong with the plugins the init file used: not loaded, not installed, not as the lockfile says, over another's keys or commands; and how long each took to load",
            check,
        ),
        (
            "plugin.eject",
            "Copy the plugin named into the configuration directory, to change it there",
            eject,
        ),
    ];
    for (name, description, run) in commands_here {
        commands.register(name, description, Handler::Workspace(run));
    }
}

type WorkspaceCommand = fn(&mut Workspace, &Args, &mut Window, &mut Context<Workspace>);

/// What the `plugin.*` commands are doing, and what they listed last.
#[derive(Default)]
struct Installs {
    /// Set while repositories are being fetched: one fetch at a time, as
    /// two would get in each other's way in the same clone.
    running: Arc<AtomicBool>,
    /// The commits listed for installing: what `plugin.install!`
    /// installs, even if a branch has moved since.
    shown: Vec<Fetched>,
    /// The commits listed for updating, if there was a list since the
    /// last change: what `plugin.update!` changes to.
    updates: Option<Vec<Fetched>>,
}

impl Global for Installs {}

/// A plugin to install, and whether the user is to see it first.
struct Wanted {
    job: Job,
    /// Not installed before, or for another ref.
    new: bool,
}

/// What is done with what was fetched.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Then {
    /// Listed, for `plugin.install!`.
    List,
    /// Listed with what changed, for `plugin.update!`.
    ListUpdates,
    Apply(Apply),
}

/// Why plugins are put at the commits fetched.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Apply {
    Install,
    Sync,
    Update,
    Rollback,
}

impl Apply {
    fn done(self) -> &'static str {
        match self {
            Apply::Install => "Installed",
            Apply::Sync => "Synced",
            Apply::Update => "Updated",
            Apply::Rollback => "Rolled back",
        }
    }
}

/// Refuses while repositories are being fetched: what is fetched would
/// be written over what is done now, or deleted under it.
fn not_fetching(cx: &mut App) -> Result<(), String> {
    let installs = cx.default_global::<Installs>();
    match installs.running.load(Ordering::SeqCst) {
        true => Err("Plugins are being fetched: wait for that first".to_string()),
        false => Ok(()),
    }
}

/// The lockfile of the configuration the init file is in.
pub(crate) fn lock_path(cx: &App) -> Result<PathBuf, String> {
    crate::script::config_dir(cx)
        .map(|dir| lock::path_in(&dir))
        .ok_or_else(|| "There is no configuration directory: set MED_CONFIG_DIR".to_string())
}

/// Where plugins from repositories are kept.
pub(crate) fn store_dir(cx: &App) -> Result<PathBuf, String> {
    cx.global::<crate::Settings>()
        .plugins_dir
        .clone()
        .ok_or_else(|| "There is nowhere to keep plugins: med has no state directory".to_string())
}

/// The job of fetching `plugin`, from a repository, at no commit yet.
fn job_for(plugin: &Plugin, store: &Path, github: &str) -> Option<Job> {
    Some(Job {
        source: plugin.source.clone(),
        kind: plugin.kind.clone(),
        url: store::url(&plugin.kind, github)?,
        repo_dir: store::repo_dir(store, &plugin.kind)?,
        git_ref: plugin.git_ref.clone(),
        path: plugin.path.clone(),
        entry: spec::entry_name(&plugin.kind, plugin.entry_file.as_deref()),
        sha: None,
        from: None,
        needed_by: None,
        implicit: plugin.implicit,
    })
}

/// The plugins from repositories the init file used, each once, or only
/// the one called `name`; and whether one by that name was used at all.
fn declared<'a>(name: &str, cx: &'a App) -> (Vec<&'a Plugin>, bool) {
    let mut seen = HashSet::new();
    let mut named = false;
    let mut found = Vec::new();
    for plugin in &cx.global::<Script>().plugins {
        if !name.is_empty() && plugin.name != name && plugin.source != name {
            continue;
        }
        named = true;
        let fetched = match plugin.kind {
            Kind::GitHub { .. } => true,
            // Not while they are taken from a checkout of med's source.
            Kind::Med(_) => crate::plugins::examples_dir(cx).is_none(),
            Kind::Local(_) => false,
        };
        if fetched && seen.insert((plugin.source.clone(), plugin.path.clone())) {
            found.push(plugin);
        }
    }
    (found, named)
}

/// What to say when nothing is to be done for `name`.
fn nothing(name: &str, named: bool, all: &str, one: &str) -> String {
    match (name.is_empty(), named) {
        (true, _) => all.to_string(),
        (false, false) => format!("The init file uses no plugin {name}"),
        (false, true) => format!("{name} {one}"),
    }
}

fn install(ws: &mut Workspace, args: &Args, window: &mut Window, cx: &mut Context<Workspace>) {
    let name = args.arg.trim();
    let wanted = match wanted(name, false, cx) {
        Ok((wanted, _)) if wanted.is_empty() => {
            let (_, named) = declared(name, cx);
            let all = "Every plugin from a repository is installed";
            return ws.set_message(nothing(name, named, all, "is installed"), cx);
        }
        Ok((wanted, _)) => wanted,
        Err(message) => return ws.set_message(message, cx),
    };
    if !args.bang && wanted.iter().any(|wanted| wanted.new) {
        let jobs = wanted.into_iter().map(|wanted| wanted.job).collect();
        return fetch(ws, jobs, Then::List, true, Vec::new(), window, cx);
    }
    let shown = &cx.default_global::<Installs>().shown;
    let (jobs, notes, follow) = install_jobs(wanted, shown, args.bang, Asked::Ex);
    if jobs.is_empty() {
        return ws.set_message(notes.join("; "), cx);
    }
    fetch(
        ws,
        jobs,
        Then::Apply(Apply::Install),
        follow,
        notes,
        window,
        cx,
    );
}

/// What `plugin.install!` fetches and checks out, given what was listed
/// last: the jobs, what to say of those left out, and whether what each
/// plugin needs is to be fetched with it.
fn install_jobs(
    wanted: Vec<Wanted>,
    shown: &[Fetched],
    bang: bool,
    asked: Asked,
) -> (Vec<Job>, Vec<String>, bool) {
    // What was listed is what is installed, even if a branch has moved
    // since; and once something was listed, nothing new that was not is
    // installed unseen.
    let mut unlisted = Vec::new();
    let mut jobs = Vec::new();
    for Wanted { mut job, new } in wanted {
        if new {
            let listed = shown.iter().find(|shown| {
                shown.job.source == job.source
                    && shown.job.path == job.path
                    && shown.job.git_ref == job.git_ref
            });
            job.sha = listed.map(|listed| listed.sha.clone());
            if job.sha.is_none() && !shown.is_empty() {
                unlisted.push(job.source);
                continue;
            }
        }
        jobs.push(job);
    }
    jobs.extend(listed_requirements(shown, &jobs));
    // With nothing listed, `!` installs straight away, and what each
    // plugin needs with it.
    let follow = bang && shown.is_empty();
    let notes = unlisted
        .iter()
        .map(|source| {
            format!(
                "{source} was not listed: {} to list it first",
                install_command(asked)
            )
        })
        .collect();
    (jobs, notes, follow)
}

fn sync(ws: &mut Workspace, args: &Args, window: &mut Window, cx: &mut Context<Workspace>) {
    let name = args.arg.trim();
    match wanted(name, true, cx) {
        Ok((wanted, notes)) if wanted.is_empty() => {
            let (_, named) = declared(name, cx);
            let all = "Every plugin is as the lockfile and use say";
            let mut said = vec![nothing(name, named, all, "is as the lockfile and use say")];
            said.extend(notes);
            ws.set_message(said.join("; "), cx);
        }
        Ok((wanted, notes)) => {
            let jobs = wanted.into_iter().map(|wanted| wanted.job).collect();
            fetch(ws, jobs, Then::Apply(Apply::Sync), false, notes, window, cx);
        }
        Err(message) => ws.set_message(message, cx),
    }
}

/// The plugins from repositories the init file used that are not
/// installed as it says, or only the one called `name`. With `sync`,
/// only those the lockfile has: the others are said, as notes.
fn wanted(name: &str, sync: bool, cx: &App) -> Result<(Vec<Wanted>, Vec<String>), String> {
    let store = store_dir(cx)?;
    let lock = lock::read(&lock_path(cx)?)?;
    let github = store::github_url(cx);
    let mut wanted = Vec::new();
    let mut notes = Vec::new();
    for plugin in declared(name, cx).0 {
        let Some(mut job) = job_for(plugin, &store, &github) else {
            continue;
        };
        let new = match lock.get(&plugin.source, plugin.path.as_deref()) {
            Some(entry) if entry.git_ref == plugin.git_ref => {
                let entry_file = plugin.entry_file.as_deref();
                let (kind, path) = (&job.kind, job.path.as_deref());
                if store::checked_out(&job.repo_dir, &entry.sha, kind, path, entry_file) {
                    continue;
                }
                // Installed elsewhere, as the lockfile says: only the
                // files are missing here.
                job.sha = Some(entry.sha.clone());
                false
            }
            // Asked for another ref than was installed: that the user
            // has seen this repository before is enough for sync.
            Some(_) => !sync,
            None if sync => {
                notes.push(format!(
                    "{} is not installed: :plugin.install",
                    plugin.source
                ));
                continue;
            }
            None => true,
        };
        wanted.push(Wanted { job, new });
    }
    // What the plugins need, as the lockfile has it: on a computer where
    // they are not yet, a plugin is not read to find what it needs.
    if name.is_empty() {
        let used: Vec<(String, Option<String>)> = declared("", cx)
            .0
            .iter()
            .map(|plugin| (plugin.source.clone(), plugin.path.clone()))
            .collect();
        let local_examples = crate::plugins::examples_dir(cx).is_some();
        for entry in lock.plugins.iter().filter(|entry| entry.implicit) {
            if used.contains(&(entry.source.clone(), entry.path.clone())) {
                continue;
            }
            let Some(mut job) = store::required(&entry.source, "", &store, &github) else {
                continue;
            };
            // Taken from a checkout of med's source, not installed.
            if local_examples && matches!(job.kind, Kind::Med(_)) {
                continue;
            }
            let (kind, path) = (&job.kind, entry.path.as_deref());
            if store::checked_out(&job.repo_dir, &entry.sha, kind, path, None) {
                continue;
            }
            job.needed_by = None;
            job.path = entry.path.clone();
            job.git_ref = entry.git_ref.clone();
            job.sha = Some(entry.sha.clone());
            wanted.push(Wanted { job, new: false });
        }
    }
    Ok((wanted, notes))
}

fn update(ws: &mut Workspace, args: &Args, window: &mut Window, cx: &mut Context<Workspace>) {
    let name = args.arg.trim();
    let mut jobs = match installed_jobs(name, cx) {
        Ok(jobs) if jobs.is_empty() => {
            let (_, named) = declared(name, cx);
            let all = "No plugin from a repository is installed";
            return ws.set_message(nothing(name, named, all, "is not installed"), cx);
        }
        Ok(jobs) => jobs,
        Err(message) => return ws.set_message(message, cx),
    };
    if !args.bang {
        return fetch(ws, jobs, Then::ListUpdates, true, Vec::new(), window, cx);
    }
    // With no list, `!` updates straight away, and installs what each
    // plugin needs now.
    let follow = cx.default_global::<Installs>().updates.is_none();
    if let Some(listed) = &cx.default_global::<Installs>().updates {
        jobs = pinned_updates(jobs, listed);
        if jobs.is_empty() {
            return ws.set_message(
                "Nothing listed to change to: :plugin.update to list what changed",
                cx,
            );
        }
    }
    fetch(
        ws,
        jobs,
        Then::Apply(Apply::Update),
        follow,
        Vec::new(),
        window,
        cx,
    );
}

/// The plugins from repositories the init file used that the lockfile
/// has, or only the one called `name`, to fetch from the commit each is
/// at.
fn installed_jobs(name: &str, cx: &App) -> Result<Vec<Job>, String> {
    let store = store_dir(cx)?;
    let lock = lock::read(&lock_path(cx)?)?;
    let github = store::github_url(cx);
    Ok(declared(name, cx)
        .0
        .into_iter()
        .filter_map(|plugin| {
            let entry = lock.get(&plugin.source, plugin.path.as_deref())?;
            let mut job = job_for(plugin, &store, &github)?;
            job.from = Some(entry.sha.clone());
            Some(job)
        })
        .collect())
}

/// `jobs` at the commits `listed` has for them, and what those need:
/// what was listed is what is changed to, and nothing that was not.
fn pinned_updates(mut jobs: Vec<Job>, listed: &[Fetched]) -> Vec<Job> {
    jobs.retain_mut(|job| {
        // Listed from the commit it is at now, not one since changed.
        let found = listed.iter().find(|listed| {
            listed.job.source == job.source
                && listed.job.path == job.path
                && listed.job.git_ref == job.git_ref
                && listed.job.from == job.from
        });
        job.sha = found.map(|found| found.sha.clone());
        job.sha.is_some()
    });
    let needed = listed_requirements(listed, &jobs);
    jobs.extend(needed);
    jobs
}

fn rollback(ws: &mut Workspace, args: &Args, window: &mut Window, cx: &mut Context<Workspace>) {
    match rollback_jobs(args.arg.trim(), cx) {
        Ok((jobs, notes)) if jobs.is_empty() => ws.set_message(notes.join("; "), cx),
        Ok((jobs, notes)) => fetch(
            ws,
            jobs,
            Then::Apply(Apply::Rollback),
            false,
            notes,
            window,
            cx,
        ),
        Err(message) => ws.set_message(message, cx),
    }
}

/// The plugins to put back at the commits they were at before.
fn rollback_jobs(name: &str, cx: &App) -> Result<(Vec<Job>, Vec<String>), String> {
    let store = store_dir(cx)?;
    let lock = lock::read(&lock_path(cx)?)?;
    let saved = state::read(&store)?;
    let github = store::github_url(cx);
    let entries: Vec<&Entry> = if name.is_empty() {
        let entries: Vec<&Entry> = lock
            .plugins
            .iter()
            .filter(|entry| {
                let key = state::key(&entry.source, entry.path.as_deref());
                saved.last_update.contains(&key)
            })
            .collect();
        if entries.is_empty() {
            return Err("No update to roll back: name a plugin".to_string());
        }
        entries
    } else {
        let entries = named_entries(&lock, name);
        if entries.is_empty() {
            return Err(format!("{name} is not installed from a repository"));
        }
        entries
    };
    let mut jobs = Vec::new();
    let mut notes = Vec::new();
    for entry in entries {
        let key = state::key(&entry.source, entry.path.as_deref());
        let Some(previous) = saved.previous(&key).cloned() else {
            notes.push(format!("{} has no commit to go back to", entry.name));
            continue;
        };
        let kind = spec::kind(&entry.source).map_err(|error| error.into_data().message)?;
        let (Some(url), Some(repo_dir)) =
            (store::url(&kind, &github), store::repo_dir(&store, &kind))
        else {
            notes.push(format!("{} is not from a repository", entry.name));
            continue;
        };
        let declared = cx
            .global::<Script>()
            .plugins
            .iter()
            .find(|plugin| plugin.source == entry.source && plugin.path == entry.path);
        let entry_file = declared.and_then(|plugin| plugin.entry_file.as_deref());
        jobs.push(Job {
            source: entry.source.clone(),
            url,
            repo_dir,
            entry: spec::entry_name(&kind, entry_file),
            kind,
            git_ref: previous.git_ref,
            path: entry.path.clone(),
            sha: Some(previous.sha),
            from: None,
            needed_by: None,
            implicit: entry.implicit,
        });
    }
    Ok((jobs, notes))
}

/// What was listed because a plugin in `jobs` `:requires` it, or one
/// that one does, at the commit listed, unless `jobs` has it already.
fn listed_requirements(listed: &[Fetched], jobs: &[Job]) -> Vec<Job> {
    let mut sources: HashSet<&str> = jobs.iter().map(|job| job.source.as_str()).collect();
    let mut needed = Vec::new();
    loop {
        let more: Vec<&Fetched> = listed
            .iter()
            .filter(|listed| {
                listed
                    .job
                    .needed_by
                    .as_deref()
                    .is_some_and(|by| sources.contains(by))
                    && !sources.contains(listed.job.source.as_str())
            })
            .collect();
        if more.is_empty() {
            return needed;
        }
        for listed in more {
            if sources.insert(&listed.job.source) {
                needed.push(Job {
                    sha: Some(listed.sha.clone()),
                    ..listed.job.clone()
                });
            }
        }
    }
}

/// The lockfile's plugins called `name`, or from that source.
fn named_entries<'a>(lock: &'a Lock, name: &str) -> Vec<&'a Entry> {
    lock.plugins
        .iter()
        .filter(|entry| entry.name == name || entry.source == name)
        .collect()
}

/// Fetch for `jobs`, off the main thread, and then do what `then` says.
/// With `follow`, what each plugin `:requires` is fetched too, unless it
/// is used or installed already; else that it is not is said. `notes`
/// are said with what is done.
fn fetch(
    ws: &mut Workspace,
    jobs: Vec<Job>,
    then: Then,
    follow: bool,
    notes: Vec<String>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let installs = cx.default_global::<Installs>();
    if installs.running.load(Ordering::SeqCst) {
        ws.set_message("Plugins are being fetched already", cx);
        return;
    }
    installs.running.store(true, Ordering::SeqCst);
    // Not before what was fetched is written down: until then, what was
    // listed is not yet what is shown.
    let done = Done(installs.running.clone());
    let sources: Vec<&str> = jobs.iter().map(|job| job.source.as_str()).collect();
    ws.set_message(format!("Fetching {}", sources.join(" ")), cx);
    let check_out = matches!(then, Then::Apply(_));
    let known = match known(&jobs, cx) {
        Ok(known) => known,
        Err(error) => return ws.set_message(error, cx),
    };
    let local_examples = crate::plugins::examples_dir(cx).is_some();
    let fetched = cx.background_spawn(async move {
        fetch_all(jobs, check_out, follow, known, local_examples, Asked::Ex)
    });
    cx.spawn_in(window, async move |this, cx| {
        let (fetched, missing) = fetched.await;
        let mut notes = notes;
        notes.extend(missing);
        this.update_in(cx, |ws, window, cx| match then {
            Then::List => list(ws, fetched, window, cx),
            Then::ListUpdates => list_updates(ws, fetched, window, cx),
            Then::Apply(why) => apply(ws, fetched, why, notes, cx),
        })
        .ok();
        drop(done);
    })
    .detach();
}

/// What installs a plugin, where the user `asked`.
fn install_command(asked: Asked) -> &'static str {
    match asked {
        Asked::Ex => ":plugin.install",
        Asked::Shell => "med plugin install",
    }
}

/// What was fetched for each job, and what a plugin needs that is not
/// installed.
type FetchedAll = (Vec<Result<Fetched, String>>, Vec<String>);

/// Fetch for `jobs`, and with `follow` what each plugin `:requires`
/// too: what was fetched, and what is needed and not installed. Blocks
/// for as long as git does.
fn fetch_all(
    jobs: Vec<Job>,
    check_out: bool,
    follow: bool,
    known: Known,
    local_examples: bool,
    asked: Asked,
) -> FetchedAll {
    let Known {
        mut sources,
        names,
        store,
        github,
    } = known;
    let mut queue: std::collections::VecDeque<Job> = jobs.into();
    let mut fetched = Vec::new();
    let mut missing = Vec::new();
    // Each repository is fetched from once: med's examples share one.
    let mut up_to_date = HashSet::new();
    while let Some(job) = queue.pop_front() {
        let result = job.fetch(check_out, &mut up_to_date);
        if let Ok(done) = &result {
            for needed in store::requires(&done.entry_text) {
                let Some(mut job) = store::required(&needed, &done.job.source, &store, &github)
                else {
                    continue;
                };
                // A copy of it in a directory is used already, or
                // med's examples are taken from a checkout of its
                // source.
                let local = local_examples && matches!(job.kind, Kind::Med(_));
                if local
                    || names.contains(&spec::plain_name(&job.kind, None))
                    || !sources.insert(needed.clone())
                {
                    continue;
                }
                // One of med's examples another needs is at its ref.
                if matches!((&job.kind, &done.job.kind), (Kind::Med(_), Kind::Med(_))) {
                    job.git_ref.clone_from(&done.job.git_ref);
                }
                if follow {
                    queue.push_back(job);
                } else {
                    missing.push(format!(
                        "{} needs {needed}, which is not installed: {}",
                        done.job.source,
                        install_command(asked)
                    ));
                }
            }
        }
        fetched.push(result);
    }
    (fetched, missing)
}

/// What a plugin `:requires` is not fetched for again: the sources of
/// the plugins that are installed, and of `jobs`, each a whole
/// repository; and the names of the plugins used from directories on
/// this computer, each a copy worked on of one that may be needed. With them, where
/// plugins are kept and where `gh:` is.
struct Known {
    sources: HashSet<String>,
    names: HashSet<String>,
    store: PathBuf,
    github: String,
}

fn known(jobs: &[Job], cx: &App) -> Result<Known, String> {
    let lock = lock::read(&lock_path(cx)?)?;
    let plugins = &cx.global::<Script>().plugins;
    let mut sources: HashSet<String> = lock
        .plugins
        .iter()
        .filter(|entry| entry.path.is_none())
        .map(|entry| entry.source.clone())
        .collect();
    sources.extend(
        plugins
            .iter()
            .filter(|plugin| plugin.installed && plugin.path.is_none())
            .map(|plugin| plugin.source.clone()),
    );
    sources.extend(
        jobs.iter()
            .filter(|job| job.path.is_none())
            .map(|job| job.source.clone()),
    );
    let names = plugins
        .iter()
        .filter(|plugin| plugin.installed && matches!(plugin.kind, Kind::Local(_)))
        .map(|plugin| plugin.name.clone())
        .collect();
    Ok(Known {
        sources,
        names,
        store: store_dir(cx)?,
        github: store::github_url(cx),
    })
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
            fetched.job.path.as_deref().map(Path::new),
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

/// What was fetched, as written out for the user to read before it is
/// installed or changed to: the text, the plugins in it, and what went
/// wrong fetching the others.
struct Listing {
    text: String,
    listed: Vec<Fetched>,
    failed: Vec<String>,
}

const INSTALL_HEADER: &str = "\
; These plugins are not installed, or not at the ref use gives.
; Their code can do anything the init file can: :plugin.install!
; installs them at the commits below.

";

const UPDATE_HEADER: &str = "\
; These plugins have changed. Their code can do anything the init
; file can: :plugin.update! changes to the commits below.

";

/// What would be installed, under `header`.
fn install_listing(fetched: Vec<Result<Fetched, String>>, header: &str) -> Listing {
    let mut text = header.to_string();
    let mut listed = Vec::new();
    let mut failed = Vec::new();
    for fetched in fetched {
        match fetched {
            Ok(fetched) => {
                let needed_by = match &fetched.job.needed_by {
                    Some(by) => format!(", which {by} needs"),
                    None => String::new(),
                };
                text.push_str(&format!(
                    "{}\n  {}{needed_by}\n  {} at {}\n\n",
                    name_of(&fetched),
                    described(&fetched.job),
                    fetched
                        .job
                        .git_ref
                        .as_deref()
                        .unwrap_or("the default branch"),
                    fetched.sha,
                ));
                listed.push(fetched);
            }
            Err(error) => failed.push(error),
        }
    }
    for error in &failed {
        text.push_str(&format!("; {error}\n"));
    }
    Listing {
        text,
        listed,
        failed,
    }
}

/// List what was fetched, for the user to read before it is installed.
fn list(
    ws: &mut Workspace,
    fetched: Vec<Result<Fetched, String>>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Listing {
        text,
        listed,
        failed,
    } = install_listing(fetched, INSTALL_HEADER);
    let message = match (listed.len(), failed.last()) {
        (0, Some(error)) => error.clone(),
        (_, Some(error)) => format!("{error}; the others are listed: :plugin.install! to install"),
        (_, None) => "Listed what would be installed: :plugin.install! to install it".to_string(),
    };
    cx.default_global::<Installs>().shown = listed;
    ws.open_scratch(TAB, Some(&text), None, window, cx);
    ws.set_message(message, cx);
}

/// What changed in each plugin since the commit it is at, under
/// `header`.
fn update_listing(fetched: Vec<Result<Fetched, String>>, header: &str) -> Listing {
    let mut text = header.to_string();
    let mut diffs = String::new();
    let mut listed = Vec::new();
    let mut current = Vec::new();
    let mut failed = Vec::new();
    for fetched in fetched {
        match fetched {
            Ok(fetched) => {
                let name = name_of(&fetched);
                if let Some(by) = &fetched.job.needed_by {
                    text.push_str(&format!(
                        "{name}\n  {}, which {by} needs now\n  new, at {}\n\n",
                        described(&fetched.job),
                        fetched.sha,
                    ));
                    listed.push(fetched);
                    continue;
                }
                let Some(changes) = &fetched.changes else {
                    current.push(name);
                    continue;
                };
                let from = fetched.job.from.as_deref().unwrap_or_default();
                text.push_str(&format!(
                    "{name}\n  {}\n  {} to {}\n",
                    described(&fetched.job),
                    store::short(from),
                    store::short(&fetched.sha),
                ));
                for line in &changes.log {
                    text.push_str(&format!("    {line}\n"));
                }
                text.push('\n');
                diffs.push_str(&format!(";; {name}\n{}\n", changes.diff));
                listed.push(fetched);
            }
            Err(error) => failed.push(error),
        }
    }
    if !current.is_empty() {
        text.push_str(&format!("; Up to date: {}\n", current.join(" ")));
    }
    for error in &failed {
        text.push_str(&format!("; {error}\n"));
    }
    if !diffs.is_empty() {
        text.push_str("\n; What changed:\n\n");
        text.push_str(&diffs);
    }
    Listing {
        text,
        listed,
        failed,
    }
}

/// List what changed in each plugin since the commit it is at, for the
/// user to read before changing to it.
fn list_updates(
    ws: &mut Workspace,
    fetched: Vec<Result<Fetched, String>>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Listing {
        text,
        listed,
        failed,
    } = update_listing(fetched, UPDATE_HEADER);
    let mut message = Vec::new();
    message.extend(failed.last().cloned());
    message.push(match listed.len() {
        0 => "Every plugin is up to date".to_string(),
        _ => "Listed what changed: :plugin.update! to change to it".to_string(),
    });
    let any = !listed.is_empty();
    cx.default_global::<Installs>().updates = Some(listed);
    if any {
        ws.open_scratch(TAB, Some(&text), None, window, cx);
    }
    ws.set_message(message.join("; "), cx);
}

/// Write what was fetched in the lockfile, remember what each plugin was
/// at before, and run the init file again to load it.
fn apply(
    ws: &mut Workspace,
    fetched: Vec<Result<Fetched, String>>,
    why: Apply,
    notes: Vec<String>,
    cx: &mut Context<Workspace>,
) {
    let installs = cx.default_global::<Installs>();
    if why == Apply::Install {
        installs.shown.clear();
    }
    if why == Apply::Update {
        installs.updates = None;
    }
    match write_fetched(fetched, why, notes, cx) {
        Ok((true, message)) => {
            // Not while this workspace is being updated: running the init
            // file tells every window.
            cx.defer(move |cx| crate::workspace::reload_init_after(Some(message), cx));
        }
        Ok((false, message)) | Err(message) => ws.set_message(message, cx),
    }
}

/// Write what was fetched in the lockfile, and remember what each plugin
/// was at before. Gives whether any plugin changed, and what to say.
fn write_fetched(
    fetched: Vec<Result<Fetched, String>>,
    why: Apply,
    notes: Vec<String>,
    cx: &App,
) -> Result<(bool, String), String> {
    let path = lock_path(cx)?;
    let store = store_dir(cx)?;
    let mut lock = lock::read(&path)?;
    let mut saved = state::read(&store)?;
    let (names, mut said) = record(&mut lock, &mut saved, fetched, why);
    if !names.is_empty() {
        // The state first: if the lockfile cannot be written after it,
        // the commits remembered are one off, not the plugins wrong.
        state::write(&store, &saved)?;
        lock::write(&path, &lock)?;
    }
    said.extend(notes);
    if names.is_empty() {
        if said.is_empty() {
            said.push("Every plugin is up to date".to_string());
        }
        return Ok((false, said.join("; ")));
    }
    said.insert(0, format!("{} {}", why.done(), names.join(" ")));
    Ok((true, said.join("; ")))
}

/// Put what was fetched in `lock`, and what each plugin was at before in
/// `saved`. Gives the names of the plugins changed, and what went wrong.
fn record(
    lock: &mut Lock,
    saved: &mut State,
    fetched: Vec<Result<Fetched, String>>,
    why: Apply,
) -> (Vec<String>, Vec<String>) {
    let mut names = Vec::new();
    let mut failed = Vec::new();
    let mut updated = Vec::new();
    for fetched in fetched {
        let fetched = match fetched {
            Ok(fetched) => fetched,
            Err(error) => {
                failed.push(error);
                continue;
            }
        };
        let name = name_of(&fetched);
        let job = fetched.job;
        let key = state::key(&job.source, job.path.as_deref());
        let before = lock
            .get(&job.source, job.path.as_deref())
            .map(|entry| state::Before {
                sha: entry.sha.clone(),
                git_ref: entry.git_ref.clone(),
            });
        let same = before
            .as_ref()
            .is_some_and(|before| before.sha == fetched.sha);
        if why == Apply::Update && same {
            continue;
        }
        match (why, before) {
            (Apply::Rollback, _) => saved.pop(&key),
            (_, Some(before)) if !same => {
                saved.push(&key, before);
                if why == Apply::Update {
                    updated.push(key.clone());
                }
            }
            _ => {}
        }
        if why == Apply::Rollback {
            saved.last_update.retain(|other| *other != key);
        }
        names.push(name.clone());
        lock.set(Entry {
            name,
            source: job.source,
            path: job.path,
            git_ref: job.git_ref,
            sha: fetched.sha,
            implicit: job.implicit,
        });
    }
    if !updated.is_empty() {
        saved.last_update = updated;
    }
    (names, failed)
}

fn enable(ws: &mut Workspace, args: &Args, _: &mut Window, cx: &mut Context<Workspace>) {
    turn(ws, args.arg.trim(), false, cx);
}

fn disable(ws: &mut Workspace, args: &Args, _: &mut Window, cx: &mut Context<Workspace>) {
    turn(ws, args.arg.trim(), true, cx);
}

/// Turn the plugin called `name` off or on, on this computer, and run the
/// init file again.
fn turn(ws: &mut Workspace, name: &str, off: bool, cx: &mut Context<Workspace>) {
    let result = (|| {
        if name.is_empty() {
            return Err("Which plugin?".to_string());
        }
        not_fetching(cx)?;
        let store = store_dir(cx)?;
        let mut saved = state::read(&store)?;
        let plugins = &cx.global::<Script>().plugins;
        let used = plugins.iter().any(|plugin| plugin.name == name);
        if !off && !saved.is_disabled(name) && plugins.iter().any(|p| p.name == name && !p.enabled)
        {
            return Err(format!(
                "{name} is turned off in the init file, with :disabled"
            ));
        }
        if saved.is_disabled(name) == off {
            return Err(format!(
                "{name} is {} already",
                if off { "disabled" } else { "enabled" }
            ));
        }
        if off && !used {
            return Err(format!("The init file uses no plugin {name}"));
        }
        saved.set_disabled(name, off);
        state::write(&store, &saved)
    })();
    match result {
        Ok(()) => {
            let done = if off { "Disabled" } else { "Enabled" };
            let message = format!("{done} {name}");
            cx.defer(move |cx| crate::workspace::reload_init_after(Some(message), cx));
        }
        Err(message) => ws.set_message(message, cx),
    }
}

fn remove(ws: &mut Workspace, args: &Args, _: &mut Window, cx: &mut Context<Workspace>) {
    match remove_plugin(args.arg.trim(), cx) {
        Ok(message) => {
            cx.defer(move |cx| crate::workspace::reload_init_after(Some(message), cx));
        }
        Err(message) => ws.set_message(message, cx),
    }
}

/// Take the plugin called `name` out of the lockfile and delete its
/// files. Gives what to say.
fn remove_plugin(name: &str, cx: &mut App) -> Result<String, String> {
    if name.is_empty() {
        return Err("Which plugin?".to_string());
    }
    not_fetching(cx)?;
    let store = store_dir(cx)?;
    let path = lock_path(cx)?;
    let mut lock = lock::read(&path)?;
    let entries: Vec<Entry> = named_entries(&lock, name).into_iter().cloned().collect();
    if entries.is_empty() {
        return Err(format!("{name} is not installed from a repository"));
    }
    let mut saved = state::read(&store)?;
    for entry in &entries {
        lock.remove(&entry.source, entry.path.as_deref());
        saved.forget(
            &state::key(&entry.source, entry.path.as_deref()),
            &entry.name,
        );
    }
    state::write(&store, &saved)?;
    lock::write(&path, &lock)?;
    // Its own repository's files: the others may be gone back to.
    let only: Vec<PathBuf> = entries
        .iter()
        .filter_map(|entry| store::repo_dir(&store, &spec::kind(&entry.source).ok()?))
        .collect();
    remove_unused(&store, &lock, Some(&only))?;
    let uses: Vec<String> = entries
        .iter()
        .map(|entry| match &entry.path {
            Some(at) => format!("(use \"{}\" :path \"{at}\")", entry.source),
            None => format!("(use \"{}\")", entry.source),
        })
        .collect();
    Ok(format!(
        "Removed {name}: take {} out of the init file",
        uses.join(" and ")
    ))
}

/// Delete the files of every commit no plugin in `lock` is at, and the
/// clones of repositories none is from; in the repositories `only` names,
/// if it is given. Gives how many checkouts were deleted.
fn remove_unused(store: &Path, lock: &Lock, only: Option<&[PathBuf]>) -> Result<usize, String> {
    let mut removed = 0;
    for repo_dir in store::repo_dirs(store) {
        if only.is_some_and(|only| !only.contains(&repo_dir)) {
            continue;
        }
        let keep: Vec<&str> = lock
            .plugins
            .iter()
            .filter(|entry| {
                spec::kind(&entry.source)
                    .ok()
                    .and_then(|kind| store::repo_dir(store, &kind))
                    .is_some_and(|dir| dir == repo_dir)
            })
            .map(|entry| entry.sha.as_str())
            .collect();
        removed += store::remove_checkouts(&repo_dir, &keep)?;
    }
    Ok(removed)
}

fn clean(ws: &mut Workspace, _: &Args, _: &mut Window, cx: &mut Context<Workspace>) {
    let message = clean_up(cx).unwrap_or_else(|error| error);
    ws.set_message(message, cx);
}

/// Take out of the lockfile what the init file did not use, and delete
/// what no plugin in it is at. Gives what to say.
fn clean_up(cx: &mut App) -> Result<String, String> {
    not_fetching(cx)?;
    let store = store_dir(cx)?;
    let path = lock_path(cx)?;
    let mut lock = lock::read(&path)?;
    // Only if the init file was seen to use all it uses is what it did
    // not use known to be unused: one stopped part way, or a plugin that
    // was not loaded, may use more.
    let plugins = &cx.global::<Script>().plugins;
    let unseen = match plugins.iter().find(|plugin| !plugin.seen()) {
        _ if !crate::script::init_finished(cx) => {
            Some("the init file did not run to its end".to_string())
        }
        Some(plugin) if plugin.put_off.is_some() => Some(format!(
            "{} is put off until it is needed, and what it needs is not known until then",
            plugin.name
        )),
        Some(plugin) => Some(format!("{} was not loaded", plugin.name)),
        None => None,
    };
    let used: HashSet<(String, Option<String>)> = plugins
        .iter()
        .map(|plugin| (plugin.source.clone(), plugin.path.clone()))
        .collect();
    let unused: Vec<Entry> = lock
        .plugins
        .iter()
        .filter(|entry| !used.contains(&(entry.source.clone(), entry.path.clone())))
        .cloned()
        .collect();
    let mut said = Vec::new();
    if let (false, Some(unseen)) = (unused.is_empty(), unseen) {
        said.push(format!("Kept the lockfile as it is: {unseen}"));
    } else if !unused.is_empty() {
        let mut saved = state::read(&store)?;
        for entry in &unused {
            lock.remove(&entry.source, entry.path.as_deref());
            saved.forget(
                &state::key(&entry.source, entry.path.as_deref()),
                &entry.name,
            );
        }
        state::write(&store, &saved)?;
        lock::write(&path, &lock)?;
        let names: Vec<&str> = unused.iter().map(|entry| entry.name.as_str()).collect();
        said.push(format!("Took {} out of the lockfile", names.join(" ")));
    }
    let removed = remove_unused(&store, &lock, None)?;
    match removed {
        0 => {}
        1 => said.push("deleted 1 checkout".to_string()),
        _ => said.push(format!("deleted {removed} checkouts")),
    }
    if said.is_empty() {
        return Ok("Nothing to clean".to_string());
    }
    Ok(said.join("; "))
}

/// The scratch tab `plugin.check` lists what it found in.
const CHECK_TAB: &str = "plugin check";

fn check(ws: &mut Workspace, _: &Args, window: &mut Window, cx: &mut Context<Workspace>) {
    let report = super::check::report(cx);
    ws.open_scratch(CHECK_TAB, Some(&report.text), None, window, cx);
    let message = match report.problems {
        0 => "No problem found with the plugins".to_string(),
        1 => "1 thing to look at: listed".to_string(),
        n => format!("{n} things to look at: listed"),
    };
    ws.set_message(message, cx);
}

fn eject(ws: &mut Workspace, args: &Args, _: &mut Window, cx: &mut Context<Workspace>) {
    let message = eject_plugin(args.arg.trim(), cx).unwrap_or_else(|error| error);
    ws.set_message(message, cx);
}

/// Copy the plugin called `name`, as it is installed, into the
/// configuration directory. Gives what to say.
fn eject_plugin(name: &str, cx: &mut App) -> Result<String, String> {
    if name.is_empty() {
        return Err("Which plugin?".to_string());
    }
    not_fetching(cx)?;
    let store = store_dir(cx)?;
    let plugin = cx
        .global::<Script>()
        .plugins
        .iter()
        .find(|plugin| plugin.name == name && plugin.installed)
        .ok_or_else(|| format!("No plugin {name} is installed"))?;
    let (Some(sha), Some(repo_dir)) = (&plugin.sha, store::repo_dir(&store, &plugin.kind)) else {
        return Err(format!("{name} is on this computer already"));
    };
    let from = store::plugin_dir(&repo_dir, sha, &plugin.kind, plugin.path.as_deref());
    let config = crate::script::config_dir(cx)
        .ok_or("There is no configuration directory: set MED_CONFIG_DIR")?;
    let to = config.join("plugins").join(name);
    if to.exists() {
        return Err(format!(
            "{} is there already",
            crate::workspace::tilde(&to.display().to_string())
        ));
    }
    let copied = match &plugin.kind {
        // One file of med's examples, which are all in one directory: it
        // alone, as the directory's entry file.
        Kind::Med(_) => std::fs::create_dir_all(&to).and_then(|()| {
            let entry = spec::entry_name(&plugin.kind, None);
            let copied = std::fs::copy(from.join(entry), to.join("init.mlisp"));
            if copied.is_err() {
                let _ = std::fs::remove_dir_all(&to);
            }
            copied.map(|_| ())
        }),
        _ => store::copy_dir(&from, &to),
    };
    copied.map_err(|error| format!("{}: {error}", to.display()))?;
    let mut new_use = format!("(use \"plugins/{name}\"");
    if let (Some(entry), false) = (&plugin.entry_file, matches!(plugin.kind, Kind::Med(_))) {
        new_use.push_str(&format!(" :entry \"{entry}\""));
    }
    new_use.push(')');
    Ok(format!(
        "Copied {name} to {}: change its use to {new_use}",
        crate::workspace::tilde(&to.display().to_string())
    ))
}

/// For `(plugin-updates function)`: fetch every plugin installed from a
/// repository, off the main thread, and call `callback` with what
/// changed in each, by the name it is used by. With `nil` and what to
/// say if it cannot. It only tells: what `plugin.update!` changes to is
/// still only what `plugin.update` listed, with the diff.
pub(super) fn updates_for_lisp(callback: med_lisp::Value, cx: &mut App) {
    use med_lisp::Value;
    let caller = crate::script::caller(cx);
    let answer = move |values: Vec<Value>, cx: &mut gpui::AsyncApp| {
        cx.update(|cx| crate::script::call_back(caller, callback, values, cx));
    };
    let jobs = (|| {
        not_fetching(cx)?;
        let store = store_dir(cx)?;
        let lock = lock::read(&lock_path(cx)?)?;
        let github = store::github_url(cx);
        let (plugins, _) = declared("", cx);
        Ok::<_, String>(
            plugins
                .into_iter()
                .filter_map(|plugin| {
                    let entry = lock.get(&plugin.source, plugin.path.as_deref())?;
                    let mut job = job_for(plugin, &store, &github)?;
                    job.from = Some(entry.sha.clone());
                    Some((plugin.name.clone(), job))
                })
                .collect::<Vec<_>>(),
        )
    })();
    let jobs = match jobs {
        Ok(jobs) => jobs,
        Err(error) => {
            cx.spawn(async move |cx| answer(vec![Value::Nil, Value::from(error)], cx))
                .detach();
            return;
        }
    };
    let installs = cx.default_global::<Installs>();
    installs.running.store(true, Ordering::SeqCst);
    let done = Done(installs.running.clone());
    let fetched = cx.background_spawn(async move {
        let mut up_to_date = HashSet::new();
        jobs.into_iter()
            .map(|(name, job)| {
                let source = job.source.clone();
                (name, source, job.fetch(false, &mut up_to_date))
            })
            .collect::<Vec<_>>()
    });
    cx.spawn(async move |cx| {
        let fetched = fetched.await;
        let mut values = Vec::new();
        let record = |fields: Vec<(&str, Value)>| {
            Value::list(
                fields
                    .into_iter()
                    .flat_map(|(name, value)| [Value::keyword(name), value]),
            )
        };
        for (name, source, result) in fetched {
            match result {
                Ok(fetched) => {
                    let from = fetched.job.from.clone().unwrap_or_default();
                    let log = fetched.changes.as_ref().map_or(Value::Nil, |changes| {
                        Value::list(changes.log.iter().map(|line| Value::from(line.as_str())))
                    });
                    values.push(record(vec![
                        ("name", Value::from(name.as_str())),
                        ("source", Value::from(source.as_str())),
                        ("from", Value::from(store::short(&from))),
                        ("to", Value::from(store::short(&fetched.sha))),
                        ("log", log),
                    ]));
                }
                Err(error) => values.push(record(vec![
                    ("name", Value::from(name.as_str())),
                    ("source", Value::from(source.as_str())),
                    ("error", Value::from(error.as_str())),
                ])),
            }
        }
        drop(done);
        answer(vec![Value::list(values), Value::Nil], cx);
    })
    .detach();
}
