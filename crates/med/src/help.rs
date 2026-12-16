//! `:help`: what a command does, and where it can be run from.
//!
//! Nothing here is written by hand. A page is made, when it is asked for,
//! from what the editor knows at that moment: the description a command
//! was registered with (or `defcommand` gave it), the ex names it goes
//! by, and the keys the tables bind to it, the init file's included.
//! Programs get the same as `(commands)`.

use crate::commands::Commands;
use crate::defaults::{EX_ARGS, ExArg};
use crate::host::record;
use crate::keymap::PanelKeymaps;
use crate::script::{APP_TABLE, MODES, Source, Thing};
use crate::{VimGlobal, script};
use gpui::App;
use med_lisp::Value;
use med_vim::{KeysFor, MapMode};
use std::fmt::Write;

/// The name of the tab the pages are shown in.
pub const TAB: &str = "help";

/// The page for `topic`: a command by its name or by one of its ex names
/// (`w`, `:w`), or with no topic the list of every command. `None` when
/// `topic` is none of those.
pub fn page(topic: &str, cx: &App) -> Option<String> {
    let topic = topic.trim();
    let topic = topic.strip_prefix(':').unwrap_or(topic);
    if topic.is_empty() {
        return Some(index(cx));
    }
    let commands = cx.global::<Commands>();
    let known = commands.get(topic).is_some() || is_engine(topic);
    let name = match known {
        true => topic.to_string(),
        false => commands.resolve_ex(topic)?.to_string(),
    };
    Some(command_page(&name, cx))
}

fn is_engine(name: &str) -> bool {
    med_vim::command_names().any(|engine| engine == name)
}

/// The name of a table, as `bind` takes it.
fn mode_table(mode: MapMode) -> &'static str {
    MODES
        .iter()
        .find(|(_, of)| *of == mode)
        .map_or("?", |(name, _)| name)
}

fn table_name(found: &KeysFor) -> String {
    match (&found.table, found.mode) {
        (None, mode) => mode_table(mode).to_string(),
        (Some(table), MapMode::Normal) => table.clone(),
        (Some(table), mode) => format!("{table}.{}", mode_table(mode)),
    }
}

/// Every key bound to `command`: the table and the keys, in `bind`'s
/// notation, the editor's tables first, then the panels', then the app's.
fn keys_for(command: &str, cx: &App) -> Vec<(String, String)> {
    let editor = cx.global::<VimGlobal>().0.keymap.keys_for(command);
    let editor = editor
        .into_iter()
        .map(|found| (table_name(&found), found.keys));
    let panels = cx.global::<PanelKeymaps>().keys_for(command);
    let app = script::app_keys_for(command, cx)
        .into_iter()
        .map(|keys| (APP_TABLE.to_string(), keys));
    editor.chain(panels).chain(app).collect()
}

/// Every command there is, for `(commands)`: those that can be run by
/// name, sorted by name, then the vim engine's own, which only keys run.
/// Each is `(:name :description :ex :keys :argument :engine)`.
pub(crate) fn commands(cx: &App) -> Value {
    let keys = |name: &str| {
        Value::list(keys_for(name, cx).into_iter().map(|(table, keys)| {
            record([("table", Value::from(table)), ("keys", Value::from(keys))])
        }))
    };
    let commands = cx.global::<Commands>();
    let named = commands.all().into_iter().map(|command| {
        let name: &str = &command.name;
        let argument = EX_ARGS.iter().find(|(of, _)| *of == name);
        let argument = match argument {
            Some((_, ExArg::File)) => Value::symbol("file"),
            Some((_, ExArg::Command)) => Value::symbol("command"),
            None => Value::Nil,
        };
        record([
            ("name", Value::from(name)),
            ("description", Value::from(&*command.description)),
            (
                "ex",
                Value::list(commands.ex_names(name).into_iter().map(Value::from)),
            ),
            ("keys", keys(name)),
            ("argument", argument),
            ("engine", Value::Bool(false)),
        ])
    });
    let mut engine: Vec<&str> = med_vim::command_names().collect();
    engine.sort();
    let engine = engine.into_iter().map(|name| {
        record([
            ("name", Value::from(name)),
            ("description", Value::Nil),
            ("ex", Value::Nil),
            ("keys", keys(name)),
            ("argument", Value::Nil),
            ("engine", Value::Bool(true)),
        ])
    });
    Value::list(named.chain(engine).collect::<Vec<_>>())
}

fn command_page(name: &str, cx: &App) -> String {
    let commands = cx.global::<Commands>();
    let mut page = String::new();
    let _ = writeln!(page, "{name}");
    match commands.get(name) {
        Some(command) => {
            let _ = writeln!(page, "{}", command.description);
            let defined = script::owners(&Thing::Command(name.to_string()), cx);
            if let Some(line) = from(defined, "Defined") {
                let _ = writeln!(page, "{line}");
            }
        }
        None => {
            let _ = writeln!(
                page,
                "One of the vim engine's own: keys can run it, the command line cannot"
            );
        }
    }

    if commands.get(name).is_some() {
        let mut ex: Vec<String> = commands
            .ex_names(name)
            .into_iter()
            .map(|ex| format!(":{ex}"))
            .collect();
        ex.push(format!(":{name}"));
        let _ = writeln!(page, "\nCommand line\n  {}", ex.join("  "));
    }

    let _ = writeln!(page, "\nKeys");
    let keys = keys_for(name, cx);
    if keys.is_empty() {
        let _ = writeln!(
            page,
            "  none: (bind 'normal \"<keys>\" \"{name}\") binds some"
        );
    }
    let width = keys.iter().map(|(table, _)| table.len()).max().unwrap_or(0);
    let keys_width = keys.iter().map(|(_, keys)| keys.len()).max().unwrap_or(0);
    for (table, keys) in &keys {
        let bound = script::owners(&Thing::Key(table.clone(), keys.clone()), cx);
        let line = match from(bound, "bound") {
            Some(by) => format!("  {table:width$}  {keys:keys_width$}  {by}"),
            None => format!("  {table:width$}  {keys}"),
        };
        let _ = writeln!(page, "{}", line.trim_end());
    }

    let _ = writeln!(page, "\n:help with no command lists them all");
    page
}

/// Where the last of `sources` came from, as `what in <file>`, and whose
/// it took the place of; `None` when nothing is known of it.
fn from(sources: &[Source], what: &str) -> Option<String> {
    let (last, before) = sources.split_last()?;
    let mut line = format!("{what} in {}", last.describe()?);
    let replaced: Vec<String> = before
        .iter()
        .filter(|source| *source != last)
        .filter_map(Source::describe)
        .collect();
    if !replaced.is_empty() {
        let _ = write!(line, ", over {}", replaced.join(", "));
    }
    Some(line)
}

/// Every command with what it says of itself, then the vim engine's with
/// the keys normal mode binds to them.
fn index(cx: &App) -> String {
    let commands = cx.global::<Commands>().all();
    let mut engine: Vec<&str> = med_vim::command_names().collect();
    engine.sort();
    let width = commands
        .iter()
        .map(|command| command.name.len())
        .chain(engine.iter().map(|name| name.len()))
        .max()
        .unwrap_or(0);

    let mut page = String::new();
    let _ = writeln!(page, "Commands: :help <command> for one\n");
    for command in &commands {
        let _ = writeln!(page, "{:width$}  {}", command.name, command.description);
    }

    let keymap = &cx.global::<VimGlobal>().0.keymap;
    let _ = writeln!(page, "\nThe vim engine's, with their keys in normal mode\n");
    for name in engine {
        let keys: Vec<String> = keymap
            .keys_for(name)
            .into_iter()
            .filter(|found| found.table.is_none() && found.mode == MapMode::Normal)
            .map(|found| found.keys)
            .collect();
        let line = format!("{name:width$}  {}", keys.join(" "));
        let _ = writeln!(page, "{}", line.trim_end());
    }
    page
}
