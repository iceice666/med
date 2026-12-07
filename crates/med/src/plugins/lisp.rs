//! What programs are told of the plugins, for a screen to show them:
//! `plugin-info`, `plugin-owner`, `plugin-updates`, `plugin-search`,
//! `plugin-add` and `module-exports`. `plugins` and `modules` are in
//! `mod.rs`, with `use`.

use super::search::{self, Found};
use super::state::{self, Searched};
use super::{Plugin, check, commands, spec};
use crate::script::{self, Script, Source, Thing, app};
use gpui::App;
use med_lisp::{Error, ErrorKind, Interp, Symbol, Value};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How long typing is waited out before GitHub is asked.
const SEARCH_DELAY: Duration = Duration::from_millis(400);

/// The search being waited for: set when another is asked for.
#[derive(Default)]
struct Searching(Arc<AtomicBool>);

impl gpui::Global for Searching {}

fn failed(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Raised, message.into())
}

fn record<'a>(fields: impl IntoIterator<Item = (&'a str, Value)>) -> Value {
    Value::list(
        fields
            .into_iter()
            .flat_map(|(name, value)| [Value::keyword(name), value]),
    )
}

fn text(text: Option<&str>) -> Value {
    text.map_or(Value::Nil, Value::from)
}

pub(super) fn define_functions(interp: &mut Interp) {
    // (plugin-info name): all there is to know of a plugin `use` was
    // given: what `plugins` says of it, with what its module form says
    // (:description :requires :med), the names its module exports, and
    // what it defined or bound (:did), each with whether it is what
    // counts still. Nil if no plugin is called that. It only reads, so a
    // panel's layout can call it.
    interp.define_native("plugin-info", 1, |call, args| {
        let name = args[0].as_str()?.to_string();
        let exports = call.interp.module_exports(Symbol::new(&name));
        let cx = call.host::<gpui::App>()?;
        let plugins = &cx.global::<Script>().plugins;
        let Some(plugin) = plugins.iter().find(|plugin| plugin.name == name) else {
            return Ok(Value::Nil);
        };
        Ok(info(plugin, plugins, exports, cx))
    });

    // (plugin-owner kind name): who defined a command, a panel or an
    // option, or bound a key, last: (:plugin :module :file), the plugin
    // nil if it was none, the file nil if none was being loaded. Kind is
    // 'command, 'panel, 'option or 'key; a key is named as `bind` names
    // it, by its table and keys: '(normal "<Space>g"). Nil if no program
    // did.
    interp.define_native("plugin-owner", 2, |call, args| {
        let cx = app(call)?;
        let thing = match args[0].as_symbol().ok().map(|kind| kind.name()) {
            Some(kind) if &*kind == "command" => Thing::Command(args[1].as_str()?.to_string()),
            Some(kind) if &*kind == "panel" => Thing::Panel(panel_name(&args[1])?),
            Some(kind) if &*kind == "option" => Thing::Option(panel_name(&args[1])?),
            // As `open-with` takes one: any case, with or without the dot.
            Some(kind) if &*kind == "opener" => {
                Thing::Opener((args[1].as_str()?.trim().trim_start_matches('.')).to_lowercase())
            }
            Some(kind) if &*kind == "key" => match args[1].to_vec()?.as_slice() {
                [table, keys] => script::key_thing(table, keys, cx)?,
                _ => return Err(failed("plugin-owner: a key is (table keys)")),
            },
            _ => {
                return Err(failed(format!(
                    "plugin-owner: expected 'command, 'panel, 'option, 'opener or 'key, got {}",
                    args[0]
                )));
            }
        };
        let plugins = &cx.global::<Script>().plugins;
        let Some(last) = script::owners(&thing, cx).last() else {
            return Ok(Value::Nil);
        };
        let plugin = check::plugin_of(last, plugins).map(|plugin| plugin.name.as_str());
        Ok(record([
            ("plugin", text(plugin)),
            ("module", Value::from(last.module.as_str())),
            ("file", text(last.file.as_deref())),
        ]))
    });

    // (plugin-updates function): fetch the plugins installed from
    // repositories, off the main thread, and call the function with a
    // list of (:name :source :from :to :log) — :log nil for one that
    // has not changed, and (:name :source :error) for one that could
    // not be fetched — and nil; or with nil and what went wrong. It only
    // tells: `plugin.update` lists what changed, with the diff, for
    // `plugin.update!` to change to.
    interp.define_native("plugin-updates", 1, |call, args| {
        let callback = function("plugin-updates", &args[0])?;
        commands::updates_for_lisp(callback, app(call)?);
        Ok(Value::Nil)
    });

    // (plugin-search query function): the repositories on GitHub with the
    // topic med-plugin that the words find, the most starred first. The
    // function is called with a list of (:repo :description :stars
    // :updated :url) and nil, or nil and what went wrong. As `grep`, it
    // waits a moment first, and only the last search asked for is
    // answered. What GitHub said is kept a few minutes; GITHUB_TOKEN, if
    // set, is sent with the search, which lets more be asked.
    interp.define_native("plugin-search", 2, |call, args| {
        let query = search::words(args[0].as_str()?);
        let callback = function("plugin-search", &args[1])?;
        search_for(query, callback, app(call)?);
        Ok(Value::Nil)
    });

    // (plugin-add source): open the init file and put (use source) at
    // its end, not saved, to be read and written with :w, then installed
    // with :plugin.install. Source is "gh:owner/repo", or "owner/repo".
    // Whether it was added: not if the init file uses it already.
    interp.define_native("plugin-add", 1, |call, args| {
        let written = args[0].as_str()?;
        let source = match written.starts_with("gh:") {
            true => written.to_string(),
            false => format!("gh:{written}"),
        };
        if !matches!(spec::kind(&source), Ok(spec::Kind::GitHub { .. })) {
            return Err(failed(format!(
                "plugin-add: expected \"gh:owner/repo\", got {written:?}"
            )));
        }
        add(&source, app(call)?).map(Value::Bool).map_err(failed)
    });

    // (module-exports name): the names a module exports, by name; nil if
    // there is no such module.
    interp.define_native("module-exports", 1, |call, args| {
        let name = match &args[0] {
            Value::Symbol(name) => *name,
            other => Symbol::new(other.as_str()?),
        };
        Ok(exports_value(call.interp.module_exports(name)))
    });
}

fn function(name: &str, value: &Value) -> Result<Value, Error> {
    match crate::panel::is_function(value) {
        true => Ok(value.clone()),
        false => Err(failed(format!(
            "{name}: expected a function to call, last, got {value}"
        ))),
    }
}

/// A panel's or option's name, as a symbol or text.
fn panel_name(value: &Value) -> Result<String, Error> {
    match value {
        Value::Symbol(name) => Ok(name.name().to_string()),
        other => Ok(other.as_str()?.to_string()),
    }
}

fn exports_value(exports: Option<Vec<Symbol>>) -> Value {
    exports.map_or(Value::Nil, |names| {
        Value::list(names.into_iter().map(Value::Symbol))
    })
}

fn info(plugin: &Plugin, plugins: &[Plugin], exports: Option<Vec<Symbol>>, cx: &App) -> Value {
    let header = plugin
        .entry
        .as_deref()
        .and_then(|entry| std::fs::read_to_string(entry).ok())
        .and_then(|text| med_lisp::Header::read(&text).ok().flatten());
    let description = header
        .as_ref()
        .and_then(|header| header.description.clone());
    let requires = header.as_ref().map_or(Value::Nil, |header| {
        Value::list(
            header
                .requires
                .iter()
                .map(|needed| Value::from(needed.as_str())),
        )
    });
    let needs = header.as_ref().and_then(|header| header.med.clone());

    // What it did, sorted, with whether a later program did it over.
    let mut did: Vec<(String, Value)> = Vec::new();
    for (thing, sources) in script::all_owners(cx) {
        let ours = |source: &Source| {
            check::plugin_of(source, plugins).is_some_and(|other| other.name == plugin.name)
        };
        if !sources.iter().any(ours) {
            continue;
        }
        let counts = sources.last().is_some_and(ours);
        let (kind, fields) = thing_fields(thing);
        let mut all = vec![("kind", Value::symbol(kind))];
        all.extend(fields);
        all.push(("counts", Value::from(counts)));
        did.push((check::described(thing), record(all)));
    }
    did.sort_by(|(a, _), (b, _)| a.cmp(b));

    let mut value = plugin.to_value().to_vec().unwrap_or_default();
    let more = [
        ("description", text(description.as_deref())),
        ("requires", requires),
        ("med", text(needs.as_deref())),
        (
            "entry",
            text(plugin.entry.as_deref().and_then(Path::to_str)),
        ),
        ("implicit", Value::from(plugin.implicit)),
        ("exports", exports_value(exports)),
        ("did", Value::list(did.into_iter().map(|(_, value)| value))),
    ];
    for (name, field) in more {
        value.push(Value::keyword(name));
        value.push(field);
    }
    Value::list(value)
}

/// What kind of thing it is, and what names it.
fn thing_fields(thing: &Thing) -> (&'static str, Vec<(&'static str, Value)>) {
    match thing {
        Thing::Command(name) => ("command", vec![("name", Value::from(name.as_str()))]),
        Thing::Panel(name) => ("panel", vec![("name", Value::from(name.as_str()))]),
        Thing::Hook(name) => ("hook", vec![("name", Value::from(name.as_str()))]),
        Thing::Option(name) => ("option", vec![("name", Value::from(name.as_str()))]),
        Thing::Opener(extension) => (
            "opener",
            vec![("extension", Value::from(extension.as_str()))],
        ),
        Thing::Key(table, keys) => (
            "key",
            vec![
                ("table", Value::from(table.as_str())),
                ("keys", Value::from(keys.as_str())),
            ],
        ),
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// What GitHub said lately of `query`, if it is not too old.
fn kept(query: &str, cx: &App) -> Option<Vec<Found>> {
    let store = commands::store_dir(cx).ok()?;
    let state = state::read(&store).ok()?;
    let searched = state.searches.get(query)?;
    (now().saturating_sub(searched.at) < search::KEPT_SECONDS).then(|| searched.found.clone())
}

/// Keep what GitHub said of `query`, and forget what is too old.
fn keep(query: &str, found: &[Found], cx: &App) {
    let Ok(store) = commands::store_dir(cx) else {
        return;
    };
    let Ok(mut state) = state::read(&store) else {
        return;
    };
    let now = now();
    state
        .searches
        .retain(|_, searched| now.saturating_sub(searched.at) < search::KEPT_SECONDS);
    state.searches.insert(
        query.to_string(),
        Searched {
            at: now,
            found: found.to_vec(),
        },
    );
    let _ = state::write(&store, &state);
}

fn found_value(found: &[Found]) -> Value {
    Value::list(found.iter().map(|found| {
        record([
            ("repo", Value::from(found.repo.as_str())),
            ("description", text(found.description.as_deref())),
            (
                "stars",
                Value::Int(i64::try_from(found.stars).unwrap_or(i64::MAX)),
            ),
            ("updated", Value::from(found.updated.as_str())),
            ("url", Value::from(found.url.as_str())),
        ])
    }))
}

fn search_for(query: String, callback: Value, cx: &mut App) {
    let caller = script::caller(cx);
    let cancel = Arc::new(AtomicBool::new(false));
    let searching = cx.default_global::<Searching>();
    std::mem::replace(&mut searching.0, cancel.clone()).store(true, Ordering::Relaxed);
    let executor = cx.background_executor().clone();
    cx.spawn(async move |cx| {
        executor.timer(SEARCH_DELAY).await;
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let kept = cx.update(|cx| kept(&query, cx));
        let result = match kept {
            Some(found) => Ok(found),
            None => {
                let token = std::env::var("GITHUB_TOKEN")
                    .ok()
                    .filter(|token| !token.trim().is_empty());
                let asked = query.clone();
                let result = executor
                    .spawn(async move { search::ask(&asked, token) })
                    .await;
                if let Ok(found) = &result {
                    cx.update(|cx| keep(&query, found, cx));
                }
                result
            }
        };
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let values = match result {
            Ok(found) => vec![found_value(&found), Value::Nil],
            Err(error) => vec![Value::Nil, Value::from(error)],
        };
        cx.update(|cx| script::call_back(caller, callback, values, cx));
    })
    .detach();
}

/// Put `(use "source")` at the end of the init file, in an editor, not
/// saved. Whether it was put there: not if the init file has it.
fn add(source: &str, cx: &mut App) -> Result<bool, String> {
    let path =
        script::init_file(cx).ok_or("There is no configuration directory: set MED_CONFIG_DIR")?;
    let line = format!("(use \"{source}\")");
    // GitHub's names are the same in any case.
    let used = cx
        .global::<Script>()
        .plugins
        .iter()
        .any(|plugin| plugin.source.eq_ignore_ascii_case(source));
    let added = script::in_workspace(cx, |workspace, window, cx| {
        if !workspace.open_at(&path, None, window, cx) {
            return Err(format!("{} could not be opened", path.display()));
        }
        let editor = workspace
            .active_editor()
            .cloned()
            .ok_or_else(|| format!("{} could not be opened", path.display()))?;
        Ok(editor.update(cx, |editor, cx| {
            let text = editor.buf.text();
            // Written there already, if not run yet; not in a comment.
            let quoted = format!("\"{}\"", source.to_lowercase());
            let written = text.lines().any(|line| {
                let line = line.trim_start();
                !line.starts_with(';') && line.to_lowercase().contains(&quoted)
            });
            if used || written {
                return false;
            }
            let end = editor.buf.len_chars();
            let before = match text.is_empty() || text.ends_with('\n') {
                true => "",
                false => "\n",
            };
            editor.replace_range(end..end, &format!("{before}{line}\n"), cx);
            // On the line, for it to be read before it is written.
            editor.move_cursor(end + before.len(), cx);
            true
        }))
    })
    .ok_or("There is no window to open the init file in")??;
    let message = match added {
        true => format!("{line} is at the end of the init file: :w, then :plugin.install"),
        false => format!("The init file uses {source} already"),
    };
    script::tell(cx, message);
    Ok(added)
}
