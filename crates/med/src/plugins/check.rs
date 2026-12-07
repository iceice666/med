//! `plugin.check`: what is wrong with the plugins the init file used, or
//! may be, all at once, where startup says only the last thing.

use super::Plugin;
use super::lock;
use super::spec::Kind;
use super::state;
use crate::script::{Script, Source, Thing};
use gpui::App;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// A plugin is said to be slow to load from this long on.
const SLOW_MS: u64 = 100;

/// What `plugin.check` finds: the text of its tab, and how many things in
/// it are to be done something about.
pub(crate) struct Report {
    pub(crate) text: String,
    pub(crate) problems: usize,
}

/// A part of the report: its lines, and whether each is a problem, or
/// only to be known.
struct Section {
    title: &'static str,
    lines: Vec<String>,
    problems: bool,
}

pub(crate) fn report(cx: &App) -> Report {
    let script = cx.global::<Script>();
    let plugins = &script.plugins;
    let mut sections = Vec::new();
    let mut section = |title, lines, problems| {
        sections.push(Section {
            title,
            lines,
            problems,
        });
    };

    if crate::script::init_stopped(cx) {
        section(
            "Init file",
            vec!["It stopped part way: what follows where it stopped did not run".to_string()],
            true,
        );
    }

    // What was not loaded, and why: med's version, what it needs, a
    // module name another has, an error in it.
    let failed = plugins
        .iter()
        .filter(|plugin| !plugin.loaded)
        .filter_map(|plugin| plugin.error.clone())
        .collect();
    section("Not loaded", failed, true);
    let config = plugins
        .iter()
        .filter(|plugin| plugin.loaded)
        .filter_map(|plugin| plugin.error.clone())
        .collect();
    section("Loaded, but its :config failed", config, true);
    section("Not installed", missing(plugins), true);
    section("Lockfile", lockfile(plugins, cx), true);
    section("Turned off", turned_off(plugins, cx), false);
    section("Put off until they are needed", put_off(plugins), false);
    section("Over another plugin", conflicts(plugins, cx), false);
    section("Not named after their module", names(plugins, cx), false);
    section("Load times", load_times(plugins), false);
    // Everything said as the init file ran, where only the last was
    // shown: a file `load`ed, as much as a plugin.
    section(
        "Said when the init file ran",
        script.init_messages.clone(),
        false,
    );

    let mut text = String::from("; What :plugin.check found. :plugin.check again to look again.\n");
    if plugins.is_empty() {
        text.push_str("\nThe init file uses no plugin.\n");
    }
    let mut problems = 0;
    for section in sections {
        if section.lines.is_empty() {
            continue;
        }
        if section.problems {
            problems += section.lines.len();
        }
        text.push_str(&format!("\n{}\n", section.title));
        for line in section.lines {
            text.push_str(&format!("  {line}\n"));
        }
    }
    Report { text, problems }
}

/// The plugins not on this computer, and what to do about each.
fn missing(plugins: &[Plugin]) -> Vec<String> {
    plugins
        .iter()
        .filter(|plugin| !plugin.installed && plugin.error.is_none())
        .map(|plugin| match plugin.kind {
            Kind::Local(_) => format!("{}: there is no such directory", plugin.source),
            _ => format!("{}: :plugin.install", plugin.source),
        })
        .collect()
}

/// The plugins put off until they are needed, and what for.
fn put_off(plugins: &[Plugin]) -> Vec<String> {
    plugins
        .iter()
        .filter_map(|plugin| {
            let lazy = &plugin.put_off.as_ref()?.lazy;
            let mut until: Vec<String> = Vec::new();
            until.extend(lazy.commands.iter().map(|command| format!(":{command}")));
            until.extend(
                lazy.languages
                    .iter()
                    .map(|language| format!("a {language} file")),
            );
            until.extend(
                lazy.keys
                    .iter()
                    .map(|(table, keys)| format!("{keys} in {table}")),
            );
            Some(format!("{}: until {}", plugin.name, until.join(", ")))
        })
        .collect()
}

/// The plugins not loaded because they are turned off, and where.
fn turned_off(plugins: &[Plugin], cx: &App) -> Vec<String> {
    let saved = super::commands::store_dir(cx)
        .ok()
        .and_then(|store| state::read(&store).ok())
        .unwrap_or_default();
    plugins
        .iter()
        .filter(|plugin| !plugin.enabled)
        .map(|plugin| {
            let here = saved.is_disabled(&plugin.name);
            match (here, plugin.disabled_by_use) {
                (true, true) => format!(
                    "{}: on this computer, and in the init file with :disabled",
                    plugin.name
                ),
                (true, false) => format!(
                    "{}: on this computer: :plugin.enable to load it",
                    plugin.name
                ),
                _ => format!("{}: in the init file, with :disabled", plugin.name),
            }
        })
        .collect()
}

/// Where `use` and the lockfile do not agree.
fn lockfile(plugins: &[Plugin], cx: &App) -> Vec<String> {
    let lock = match super::commands::lock_path(cx).and_then(|path| lock::read(&path)) {
        Ok(lock) => lock,
        Err(error) => return vec![error],
    };
    let named = |git_ref: &Option<String>| {
        git_ref
            .clone()
            .unwrap_or_else(|| "the default branch".to_string())
    };
    let local_examples = super::examples_dir(cx).is_some();
    let mut said = Vec::new();
    for plugin in plugins {
        let installed = match plugin.kind {
            Kind::GitHub { .. } => true,
            // Taken from a checkout of med's source, not installed.
            Kind::Med(_) => !local_examples,
            Kind::Local(_) => false,
        };
        if !installed || !plugin.installed {
            continue;
        }
        if let Some(entry) = lock.get(&plugin.source, plugin.path.as_deref())
            && entry.git_ref != plugin.git_ref
        {
            said.push(format!(
                "{}: use asks for {}, but {} is installed: :plugin.sync",
                plugin.source,
                named(&plugin.git_ref),
                named(&entry.git_ref)
            ));
        }
    }
    // What the init file did not use is known only as `plugin.clean`
    // knows it: when it ran to its end, and every plugin was loaded.
    let seen_all = crate::script::init_finished(cx) && plugins.iter().all(Plugin::seen);
    if seen_all {
        for entry in &lock.plugins {
            let used = plugins
                .iter()
                .any(|plugin| plugin.source == entry.source && plugin.path == entry.path);
            if !used {
                said.push(format!(
                    "{} is in the lockfile, but not used: :plugin.clean",
                    entry.source
                ));
            }
        }
    }
    said
}

/// The plugin that did something, if a plugin did: the one whose module
/// it was done in, or else the one whose entry file, or directory, the
/// file being loaded then is.
pub(super) fn plugin_of<'a>(source: &Source, plugins: &'a [Plugin]) -> Option<&'a Plugin> {
    if source.module != "user"
        && let Some(plugin) = plugins
            .iter()
            .find(|plugin| plugin.name == source.module && plugin.entry.is_some())
    {
        return Some(plugin);
    }
    let file = canonical(Path::new(source.file.as_deref()?));
    if let Some(plugin) = plugins
        .iter()
        .find(|plugin| plugin.entry.as_deref() == Some(file.as_path()))
    {
        return Some(plugin);
    }
    // A file the plugin loads: the plugin of the deepest directory.
    plugins
        .iter()
        .filter_map(|plugin| Some((plugin, plugin.entry.as_deref()?.parent()?)))
        .filter(|(_, dir)| file.starts_with(dir))
        .max_by_key(|(_, dir)| dir.components().count())
        .map(|(plugin, _)| plugin)
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// What one plugin bound, defined or set over what another did before
/// it: the later one counts. Not what the init file itself did last,
/// which is the user's say.
fn conflicts(plugins: &[Plugin], cx: &App) -> Vec<String> {
    // (the one that counts, one it is over) -> what.
    let mut over: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    for (thing, sources) in crate::script::all_owners(cx) {
        // Every plugin may add to a hook.
        if matches!(thing, Thing::Hook(_)) {
            continue;
        }
        let Some(last) = sources.last().and_then(|source| plugin_of(source, plugins)) else {
            continue;
        };
        for source in &sources[..sources.len() - 1] {
            if let Some(earlier) = plugin_of(source, plugins)
                && earlier.name != last.name
            {
                over.entry((last.name.clone(), earlier.name.clone()))
                    .or_default()
                    .insert(described(thing));
            }
        }
    }
    over.into_iter()
        .map(|((later, earlier), what)| {
            let what: Vec<String> = what.into_iter().collect();
            format!("{later} over {earlier}: {}", what.join(", "))
        })
        .collect()
}

pub(super) fn described(thing: &Thing) -> String {
    match thing {
        Thing::Command(name) => format!("command {name}"),
        Thing::Key(table, keys) => format!("key {keys} in {table}"),
        Thing::Panel(name) => format!("panel {name}"),
        Thing::Hook(name) => format!("hook {name}"),
        Thing::Option(name) => format!("option {name}"),
        Thing::Opener(extension) => format!("open-with {extension}"),
    }
}

/// Commands and panels a plugin made that are not named after its
/// module, as `harpoon.mark` and `harpoon` would be for `harpoon`: they
/// are everyone's, and may be another's.
fn names(plugins: &[Plugin], cx: &App) -> Vec<String> {
    let mut said = Vec::new();
    for (thing, sources) in crate::script::all_owners(cx) {
        let Some(source) = sources.last() else {
            continue;
        };
        if source.module == "user" || plugin_of(source, plugins).is_none() {
            continue;
        }
        let module = &source.module;
        let fits = match thing {
            Thing::Command(name) => name.starts_with(&format!("{module}.")),
            Thing::Panel(name) => name == module || name.starts_with(&format!("{module}-")),
            _ => true,
        };
        if !fits {
            said.push(format!("{module}: {}", described(thing)));
        }
    }
    said.sort();
    said
}

/// How long each plugin took to load, the slowest first.
fn load_times(plugins: &[Plugin]) -> Vec<String> {
    let mut loaded: Vec<&Plugin> = plugins.iter().filter(|plugin| plugin.loaded).collect();
    loaded.sort_by_key(|plugin| std::cmp::Reverse(plugin.load_ms));
    loaded
        .iter()
        .map(|plugin| {
            let ms = plugin.load_ms.unwrap_or(0);
            let slow = if ms >= SLOW_MS { "  (slow)" } else { "" };
            format!("{ms:>5} ms  {}{slow}", plugin.name)
        })
        .collect()
}
