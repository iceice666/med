//! Plugins: a directory of programs, declared with `use` in the init
//! file. Its entry file is run as `load` runs one, after what its
//! `module` form says of it is read without running anything.

mod check;
mod commands;
mod lisp;
mod lock;
mod search;
mod spec;
mod state;
mod store;
mod version;

pub(crate) use commands::register;
#[cfg(test)]
pub(crate) use store::GitHub;

use crate::script::{self, Script, Thing, app};
use med_lisp::{Arity, Call, Error, ErrorKind, Header, Interp, Value};
use spec::{Kind, Spec};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// A plugin `use` was given since the init file was last run.
pub(crate) struct Plugin {
    /// The name of its module, or of its directory if it declares none.
    pub(crate) name: String,
    /// Where it is, as `use` was given it.
    pub(crate) source: String,
    pub(crate) git_ref: Option<String>,
    /// The commit it is installed at, from a repository.
    pub(crate) sha: Option<String>,
    /// Whether it is on this computer.
    pub(crate) installed: bool,
    /// Not `:disabled`.
    pub(crate) enabled: bool,
    /// Its `use` says `:disabled`.
    pub(crate) disabled_by_use: bool,
    /// Its entry file ran to the end.
    pub(crate) loaded: bool,
    /// What went wrong in it.
    pub(crate) error: Option<String>,
    /// How long its entry file took to run.
    pub(crate) load_ms: Option<u64>,
    /// Its entry file, the same however it was written.
    entry: Option<PathBuf>,
    /// Its entry file is running now.
    running: bool,
    /// Where it comes from, the directory in that, and its entry file,
    /// as `use` gave them: what `plugin.install` fetches.
    kind: Kind,
    path: Option<String>,
    entry_file: Option<String>,
    /// Used only because another plugin `:requires` it.
    pub(crate) implicit: bool,
    /// What `use` put off until it is needed, while it is.
    pub(crate) put_off: Option<PutOff>,
}

/// A plugin `use` put off until it is needed (`:on-command`,
/// `:on-language`, `:on-key`), as it is to be loaded then.
pub(crate) struct PutOff {
    /// What `use` was given, but for what it is put off until.
    args: Vec<Value>,
    /// The file that used it: what it names is found from there.
    from: Option<PathBuf>,
    pub(crate) lazy: spec::Lazy,
    /// Its module form `:requires` others, which are not used until it
    /// is loaded.
    needs: bool,
}

impl Plugin {
    /// All it uses is known: it is loaded, or put off but needs nothing
    /// else.
    pub(crate) fn seen(&self) -> bool {
        self.loaded || self.put_off.as_ref().is_some_and(|put_off| !put_off.needs)
    }

    fn to_value(&self) -> Value {
        let text = |text: &Option<String>| text.as_deref().map_or(Value::Nil, Value::from);
        let fields = [
            ("name", Value::from(self.name.as_str())),
            ("source", Value::from(self.source.as_str())),
            ("ref", text(&self.git_ref)),
            ("sha", text(&self.sha)),
            ("installed", Value::from(self.installed)),
            ("enabled", Value::from(self.enabled)),
            ("loaded", Value::from(self.loaded)),
            ("put-off", Value::from(self.put_off.is_some())),
            ("error", text(&self.error)),
            (
                "load-ms",
                self.load_ms.map_or(Value::Nil, |ms| {
                    Value::from(i64::try_from(ms).unwrap_or(i64::MAX))
                }),
            ),
        ];
        Value::list(
            fields
                .into_iter()
                .flat_map(|(name, value)| [Value::keyword(name), value]),
        )
    }
}

pub(crate) fn define_functions(interp: &mut Interp) {
    // (use source :option value ...): load a plugin, now, where the init
    // file says so. See docs/lisp.md. It gives the plugin's name, or nil
    // if it was not loaded; what went wrong in it is said, and does not
    // stop the program that uses it.
    interp.define_native("use", Arity::at_least(1), use_plugin);

    // (plugins): what `use` was given, as
    // ((:name :source :ref :sha :installed :enabled :loaded :put-off
    // :error :load-ms) ...).
    interp.define_native("plugins", 0, |call, _| {
        let cx = call.host::<gpui::App>()?;
        let plugins = &cx.global::<Script>().plugins;
        Ok(Value::list(plugins.iter().map(Plugin::to_value)))
    });

    lisp::define_functions(interp);

    // (plugin-load name [path]): load a plugin `use` put off until it is
    // needed, now. Whether it was loaded now. Given the path of a file
    // just entered, what the plugin adds to buffer-entered is told of it.
    interp.define_native("plugin-load", Arity::between(1, 2), |call, args| {
        let name = args[0].as_str()?.to_string();
        let entered = args.get(1).cloned();
        let before = script::hook_functions("buffer-entered", app(call)?).len();
        let loaded = load_put_off(call, &name)?;
        if loaded && let Some(path) = entered {
            let added = script::hook_functions("buffer-entered", app(call)?);
            for function in added.iter().skip(before) {
                if let Err(error) =
                    call.interp
                        .call(function, std::slice::from_ref(&path), call.host)
                {
                    script::tell(app(call)?, format!("{name}: buffer-entered: {error}"));
                }
            }
        }
        Ok(Value::from(loaded))
    });

    // (modules): the names of the modules there are, `user` first.
    interp.define_native("modules", 0, |call, _| {
        Ok(Value::list(
            call.interp.module_names().into_iter().map(Value::Symbol),
        ))
    });
}

fn use_plugin(call: &mut Call<'_>, args: &[Value]) -> Result<Value, Error> {
    let spec = spec::parse(args)?;
    let mut plugin = Plugin {
        name: spec::plain_name(&spec.kind, spec.path.as_deref().map(Path::new)),
        source: spec.written.clone(),
        git_ref: spec.git_ref.clone(),
        sha: None,
        installed: false,
        enabled: !spec.disabled,
        disabled_by_use: spec.disabled,
        loaded: false,
        error: None,
        load_ms: None,
        entry: None,
        running: false,
        kind: spec.kind.clone(),
        path: spec.path.clone(),
        entry_file: spec.entry.clone(),
        implicit: false,
        put_off: None,
    };
    let cx = app(call)?;
    let dir = match &spec.kind {
        Kind::Local(given) => {
            let mut dir = script::local_path(given, cx)?;
            if let Some(path) = &spec.path {
                dir = dir.join(path);
            }
            plugin.name = spec::plain_name(&spec.kind, Some(&dir));
            if !dir.is_dir() {
                script::tell(
                    cx,
                    format!("{}: there is no directory {}", spec.written, shown(&dir)),
                );
                cx.global_mut::<Script>().plugins.push(plugin);
                return Ok(Value::Nil);
            }
            dir
        }
        // med's examples from a checkout of med's source, as they are.
        Kind::Med(_) if let Some(examples) = examples_dir(cx) => {
            if !examples.join(spec::entry_name(&spec.kind, None)).is_file() {
                let message = format!(
                    "{}: there is no such example in {}",
                    spec.written,
                    shown(&examples)
                );
                return Ok(failed(cx, plugin, message));
            }
            examples
        }
        Kind::GitHub { .. } | Kind::Med(_) => match installed(&spec, cx) {
            Ok((dir, sha)) => {
                plugin.sha = Some(sha);
                dir
            }
            Err((sha, message)) => {
                plugin.sha = sha;
                script::tell(cx, message);
                cx.global_mut::<Script>().plugins.push(plugin);
                return Ok(Value::Nil);
            }
        },
    };
    plugin.installed = true;
    let entry = dir.join(spec::entry_name(&spec.kind, spec.entry.as_deref()));
    let source = match std::fs::read_to_string(&entry) {
        Ok(source) => source,
        Err(error) => return Ok(failed(cx, plugin, format!("{}: {error}", shown(&entry)))),
    };
    let header = match Header::read(&source) {
        Ok(header) => header,
        Err(error) => {
            return Ok(failed(
                cx,
                plugin,
                script::in_file(&entry.display(), &error),
            ));
        }
    };
    if let Some(header) = &header {
        plugin.name = header.name.name().to_string();
    }
    // Turned off on this computer.
    if let Some(store) = cx.global::<crate::Settings>().plugins_dir.clone() {
        match state::read(&store) {
            Ok(saved) if saved.is_disabled(&plugin.name) => plugin.enabled = false,
            Ok(_) => {}
            Err(error) => script::tell(cx, error),
        }
    }
    // A version of med it does not run on, nothing in it is run on.
    if plugin.enabled
        && let Some(needs) = header.as_ref().and_then(|header| header.med.as_deref())
        && let Err(why) = version::check(needs, version::MED)
    {
        let message = format!("{}: {why}", plugin.name);
        return Ok(failed(cx, plugin, message));
    }
    let canonical = std::fs::canonicalize(&entry).unwrap_or_else(|_| entry.clone());
    plugin.entry = Some(canonical.clone());
    // Put off, unless a file of its language is up already.
    let up = script::languages_up(cx);
    let put_off = !spec.lazy.is_empty()
        && !up
            .iter()
            .any(|language| spec.lazy.languages.contains(language));
    let used_from = script::loading_path(cx);
    let plugins = &mut cx.global_mut::<Script>().plugins;
    // Used again: once it is loaded, only what is to be done then.
    if let Some(at) = plugins
        .iter()
        .position(|earlier| earlier.entry.as_ref() == Some(&canonical))
    {
        let earlier = &plugins[at];
        if earlier.running {
            return Err(Error::new(
                ErrorKind::Raised,
                format!("use: {} is being loaded already", spec.written),
            ));
        }
        if earlier.loaded {
            if spec.disabled {
                let why = if earlier.implicit {
                    "as a plugin needs it"
                } else {
                    "by a use before"
                };
                let message = format!(
                    "{}: it is loaded already, {why}: :disabled does nothing",
                    spec.written
                );
                script::tell(cx, message);
                return Ok(Value::Nil);
            }
            // Named by the init file too, not only needed: what this `use`
            // asks for is what it is fetched as from now on.
            if earlier.implicit {
                let earlier = &mut plugins[at];
                earlier.implicit = false;
                earlier.entry_file = spec.entry.clone();
                if earlier.git_ref != spec.git_ref {
                    let message = other_ref(&spec, &earlier.git_ref, earlier.sha.as_deref());
                    earlier.git_ref = spec.git_ref.clone();
                    script::tell(cx, message);
                }
            }
            return Ok(configure(call, &canonical, spec.config));
        }
        // Left out or broken before: this is the one that counts.
        plugins.remove(at);
    }
    if let Some(other) = plugins.iter().find(|other| other.name == plugin.name) {
        let message = format!(
            "{}: there is a plugin called {} already, {}",
            spec.written, plugin.name, other.source
        );
        return Ok(failed(cx, plugin, message));
    }
    if !plugin.enabled {
        plugins.push(plugin);
        return Ok(Value::Nil);
    }
    if put_off {
        // What can be wrong, a key table there is not, is found before
        // any of it is done.
        let stand_ins = match stand_in_program(&plugin.name, &spec.lazy, cx) {
            Ok(stand_ins) => stand_ins,
            Err(error) => {
                let message = format!("{}: {error}", spec.written);
                return Ok(failed(cx, plugin, message));
            }
        };
        plugin.put_off = Some(PutOff {
            args: without_lazy(args),
            from: used_from,
            lazy: spec.lazy.clone(),
            needs: header
                .as_ref()
                .is_some_and(|header| !header.requires.is_empty()),
        });
        let module = match header {
            Some(_) => plugin.name.clone(),
            None => "user".to_string(),
        };
        cx.global_mut::<Script>().plugins.push(plugin);
        // A name `defcommand` will not take: what was made stays, but
        // the plugin is not put off, and the init file goes on.
        if let Err(error) = stand_in(call, stand_ins, &canonical, module) {
            let cx = app(call)?;
            let message = format!("{}: {error}", spec.written);
            if let Some(plugin) = find(cx, &canonical) {
                plugin.put_off = None;
                plugin.error = Some(message.clone());
            }
            script::tell(cx, message);
        }
        return Ok(Value::Nil);
    }
    plugin.running = true;
    plugins.push(plugin);

    // What it needs, first, as `use` would load each: depth first.
    let requires = header.as_ref().map(|header| header.requires.clone());
    for needed in requires.unwrap_or_default() {
        if let Err(why) = require(call, &needed, &spec) {
            let cx = app(call)?;
            let Some(plugin) = find(cx, &canonical) else {
                return Ok(Value::Nil);
            };
            plugin.running = false;
            let message = format!("{}: it needs {needed}, {why}", plugin.name);
            plugin.error = Some(message.clone());
            script::tell(cx, message);
            return Ok(Value::Nil);
        }
    }

    let origin = canonical.display().to_string();
    let started = Instant::now();
    // A plugin without a module of its own is in `user`, whoever uses it.
    let result = script::run_file(call, &entry, &source, &origin, header.is_none());
    let load_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let cx = app(call)?;
    let error = match result {
        Ok(Ok(_)) => None,
        Ok(Err(error)) => Some(script::in_file(&entry.display(), &error)),
        Err(error) => Some(error.to_string()),
    };
    let Some(plugin) = find(cx, &canonical) else {
        return Ok(Value::Nil);
    };
    plugin.running = false;
    plugin.load_ms = Some(load_ms);
    plugin.loaded = error.is_none();
    if let Some(error) = error {
        plugin.error = Some(error.clone());
        script::tell(cx, error);
        return Ok(Value::Nil);
    }
    Ok(configure(call, &canonical, spec.config))
}

/// Load the plugin `needed` names for one that `:requires` it, as `use`
/// would, unless it is loaded already. If it cannot be, why not.
fn require(call: &mut Call<'_>, needed: &str, by: &Spec) -> Result<(), String> {
    // Used already from there, or as a copy of its own: one by the same
    // name, as one from a directory on this computer is while it is
    // worked on.
    let plain = spec::kind(needed)
        .ok()
        .map(|kind| spec::plain_name(&kind, None));
    let used = |cx: &gpui::App| {
        let plugins = &cx.global::<Script>().plugins;
        plugins
            .iter()
            .rposition(|plugin| plugin.source == needed && plugin.path.is_none())
            .or_else(|| {
                let plain = plain.as_deref()?;
                plugins.iter().rposition(|plugin| {
                    plugin.name == plain && matches!(plugin.kind, Kind::Local(_))
                })
            })
    };
    let cx = app(call).map_err(|error| error.to_string())?;
    if used(cx).is_none() {
        let mut args = vec![Value::from(needed)];
        if let Some(git_ref) = required_ref(needed, by, cx) {
            args.extend([Value::keyword("ref"), Value::from(git_ref.as_str())]);
        }
        use_plugin(call, &args).map_err(|error| error.message)?;
        let cx = app(call).map_err(|error| error.to_string())?;
        if let Some(at) = used(cx) {
            cx.global_mut::<Script>().plugins[at].implicit = true;
        }
    }
    let cx = app(call).map_err(|error| error.to_string())?;
    let Some(mut at) = used(cx) else {
        return Err("which is not there".to_string());
    };
    // Put off until it is needed: it is now.
    let plugin = &cx.global::<Script>().plugins[at];
    if plugin.put_off.is_some() {
        let name = plugin.name.clone();
        load_put_off(call, &name).map_err(|error| error.message)?;
        let cx = app(call).map_err(|error| error.to_string())?;
        at = used(cx).ok_or("which is not there")?;
    }
    let cx = app(call).map_err(|error| error.to_string())?;
    let plugin = &cx.global::<Script>().plugins[at];
    Err(match plugin {
        _ if plugin.loaded => return Ok(()),
        _ if plugin.running => "which is being loaded, and needs it in turn".to_string(),
        _ if plugin.error.is_some() => "which was not loaded".to_string(),
        _ if !plugin.installed => "which is not installed".to_string(),
        _ if !plugin.enabled => "which is disabled".to_string(),
        _ => "which was not loaded".to_string(),
    })
}

/// The ref the plugin `source` names is used at for `by`, which needs
/// it. One of med's examples another needs is at that one's ref, so that
/// they are of one version, and go to the next together. One from GitHub
/// is at the ref the lockfile says it was installed for: what `use`
/// would check it against.
fn required_ref(source: &str, by: &Spec, cx: &gpui::App) -> Option<String> {
    match spec::kind(source) {
        Ok(Kind::Med(_)) => match by.kind {
            Kind::Med(_) => by.git_ref.clone(),
            _ => None,
        },
        Ok(Kind::GitHub { .. }) => {
            let lock = lock::read(&commands::lock_path(cx).ok()?).ok()?;
            lock.get(source, None)?.git_ref.clone()
        }
        _ => None,
    }
}

/// What to say when `use` asks for another ref than `installed`.
fn other_ref(spec: &Spec, installed: &Option<String>, sha: Option<&str>) -> String {
    let named = |git_ref: &Option<String>| {
        git_ref
            .clone()
            .unwrap_or_else(|| "the default branch".to_string())
    };
    let at = sha.map_or(String::new(), |sha| format!(" ({})", store::short(sha)));
    format!(
        "{}: use asks for {}, but {}{at} is installed: :plugin.sync to change it",
        spec.written,
        named(&spec.git_ref),
        named(installed),
    )
}

/// Call a loaded plugin's `:config`, if it has one: what goes wrong in
/// it is the plugin's, and said.
fn configure(call: &mut Call<'_>, entry: &Path, config: Option<Value>) -> Value {
    let result = match &config {
        Some(config) => call.interp.call(config, &[], call.host).map(|_| ()),
        None => Ok(()),
    };
    let Ok(cx) = app(call) else {
        return Value::Nil;
    };
    let file = script::loading_file(cx);
    let Some(plugin) = find(cx, entry) else {
        return Value::Nil;
    };
    let name = Value::from(plugin.name.as_str());
    if let Err(error) = result {
        // Where the function is: in the file that used the plugin.
        let error = match &file {
            Some(file) => script::in_file(file, &error),
            None => error.to_string(),
        };
        let message = format!("{} :config: {error}", plugin.name);
        plugin.error = Some(message.clone());
        script::tell(cx, message);
    }
    name
}

/// The plugin whose entry file is `entry`.
fn find<'a>(cx: &'a mut gpui::App, entry: &Path) -> Option<&'a mut Plugin> {
    cx.global_mut::<Script>()
        .plugins
        .iter_mut()
        .find(|plugin| plugin.entry.as_deref() == Some(entry))
}

/// Keep a plugin that went wrong, say what, and give nil.
fn failed(cx: &mut gpui::App, mut plugin: Plugin, message: String) -> Value {
    plugin.error = Some(message.clone());
    script::tell(cx, message);
    cx.global_mut::<Script>().plugins.push(plugin);
    Value::Nil
}

/// Where a plugin from a repository is checked out, as the lockfile says,
/// and the commit; or, if it is not, what to say, with the commit if the
/// lockfile has one. Nothing is fetched or checked out here.
fn installed(
    spec: &Spec,
    cx: &mut gpui::App,
) -> Result<(PathBuf, String), (Option<String>, String)> {
    let not_installed = || {
        (
            None,
            format!("{} is not installed: :plugin.install", spec.written),
        )
    };
    let Some(store) = cx.global::<crate::Settings>().plugins_dir.clone() else {
        return Err(not_installed());
    };
    let lock = commands::lock_path(cx)
        .and_then(|path| lock::read(&path))
        .map_err(|error| (None, error))?;
    let Some(entry) = lock.get(&spec.written, spec.path.as_deref()) else {
        return Err(not_installed());
    };
    let sha = entry.sha.clone();
    let repo_dir = store::repo_dir(&store, &spec.kind).ok_or_else(not_installed)?;
    let (path, entry_file) = (spec.path.as_deref(), spec.entry.as_deref());
    if !store::checked_out(&repo_dir, &sha, &spec.kind, path, entry_file) {
        let message = format!(
            "{} is installed at {}, but not on this computer: :plugin.sync",
            spec.written,
            store::short(&sha)
        );
        return Err((Some(sha), message));
    }
    if entry.git_ref != spec.git_ref {
        script::tell(cx, other_ref(spec, &entry.git_ref, Some(&sha)));
    }
    Ok((store::plugin_dir(&repo_dir, &sha, &spec.kind, path), sha))
}

/// Where `med:` plugins are taken from as they are, not installed: a
/// checkout of med's source's `examples/`, as `MED_EXAMPLES_DIR` or the
/// `med-examples-dir` option gives it.
pub(crate) fn examples_dir(cx: &gpui::App) -> Option<PathBuf> {
    cx.global::<crate::Settings>().examples_dir.clone()
}

fn shown(path: &Path) -> String {
    crate::workspace::tilde(&path.display().to_string())
}

/// What `use` was given, without what the plugin is put off until.
fn without_lazy(args: &[Value]) -> Vec<Value> {
    let mut kept = args[..1.min(args.len())].to_vec();
    for pair in args.get(1..).unwrap_or_default().chunks(2) {
        let lazy = matches!(&pair[0], Value::Keyword(option)
            if matches!(&*option.name(), "on-command" | "on-language" | "on-key"));
        if !lazy {
            kept.extend(pair.iter().cloned());
        }
    }
    kept
}

/// What stands in for a plugin put off until it is needed: the program
/// that makes it, and what that program does, for `:help` to say is the
/// plugin's. See [`stand_in_program`].
struct StandIns {
    program: String,
    things: Vec<Thing>,
}

/// Stand in for a plugin put off until it is needed: a command of each
/// name it is put off until, which loads it and runs its own; a command
/// bound to each of the keys, which loads it and types them again, in an
/// editor's modes; and a function added to buffer-entered, which loads
/// it once a file of one of the languages is entered.
///
/// The names the program calls are core's (`core/run`), so the init file
/// or a plugin that defines its own `run` does not change it. A key
/// table there is not is found here, before any of it is done.
fn stand_in_program(name: &str, lazy: &spec::Lazy, cx: &gpui::App) -> Result<StandIns, Error> {
    let quoted = |text: &str| Value::from(text).to_string();
    let plugin = quoted(name);
    // Said when it is wanted again after it failed to load.
    let failed = format!(
        "((core/get (core/plugin-info {plugin}) :error)\n\
         \x20  (core/message (core/get (core/plugin-info {plugin}) :error)))"
    );
    let mut program = String::new();
    let mut things = Vec::new();
    for command in &lazy.commands {
        let named = quoted(command);
        let missing = quoted(&format!("{name} is loaded, but has no command {command}"));
        program.push_str(&format!(
            "(core/defcommand {named} {}\n\
             \x20 (fn ()\n\
             \x20   (cond ((core/plugin-load {plugin})\n\
             \x20          (core/run (if core/command-bang (core/str {named} \"!\") {named})\n\
             \x20                    core/command-arg))\n\
             \x20         ((core/get (core/plugin-info {plugin}) :loaded)\n\
             \x20          (core/message {missing}))\n\
             \x20         {failed})))\n",
            quoted(&format!("Load the plugin {name}, then run {command}")),
        ));
        things.push(Thing::Command(command.clone()));
    }
    for (at, (table, keys)) in lazy.keys.iter().enumerate() {
        let command = match lazy.keys.len() {
            1 => format!("{name}.load"),
            _ => format!("{name}.load_{}", at + 1),
        };
        let mode = matches!(table, Value::Symbol(table)
            if script::MODES.iter().any(|(mode, _)| *mode == &*table.name()));
        let again = match mode {
            true => format!("(core/feed-keys {})", quoted(keys)),
            false => "nil".to_string(),
        };
        program.push_str(&format!(
            "(core/defcommand {} {}\n\
             \x20 (fn () (cond ((core/plugin-load {plugin}) {again}) {failed})))\n\
             (core/bind '{table} {} {})\n",
            quoted(&command),
            quoted(&format!("Load the plugin {name}, then go on with {keys}")),
            quoted(keys),
            quoted(&command),
        ));
        things.push(script::key_thing(table, &Value::from(keys.as_str()), cx)?);
        things.push(Thing::Command(command));
    }
    if !lazy.languages.is_empty() {
        let languages: Vec<String> = lazy.languages.iter().map(|l| quoted(l)).collect();
        program.push_str(&format!(
            "(core/add-hook 'buffer-entered\n\
             \x20 (fn (path)\n\
             \x20   (when (core/member? (core/buffer-language) (core/list {}))\n\
             \x20     (core/plugin-load {plugin} path))))\n",
            languages.join(" ")
        ));
    }
    Ok(StandIns { program, things })
}

/// Run what [`stand_in_program`] made, and say what it did is the
/// plugin's: `module` is the one its file is in, `user` if it has none.
fn stand_in(
    call: &mut Call<'_>,
    stand_ins: StandIns,
    entry: &Path,
    module: String,
) -> Result<(), Error> {
    let cx = app(call)?;
    let before: Vec<usize> = (stand_ins.things.iter())
        .map(|thing| script::owner_count(thing, cx))
        .collect();
    call.interp
        .eval_user_file(&stand_ins.program, None, call.host)?;
    let cx = app(call)?;
    let source = script::Source {
        file: Some(entry.display().to_string()),
        module,
    };
    for (thing, before) in stand_ins.things.into_iter().zip(before) {
        script::set_owner(thing, before, source.clone(), cx);
    }
    Ok(())
}

/// Load the plugin called `name` that `use` put off, now, as `use` would
/// have then. Whether it was loaded.
fn load_put_off(call: &mut Call<'_>, name: &str) -> Result<bool, Error> {
    let cx = app(call)?;
    let plugins = &mut cx.global_mut::<Script>().plugins;
    let Some(put_off) = plugins
        .iter_mut()
        .find(|plugin| plugin.name == name)
        .and_then(|plugin| plugin.put_off.take())
    else {
        return Ok(false);
    };
    let PutOff { args, from, .. } = put_off;
    script::as_if_loading(call, from, |call| use_plugin(call, &args))??;
    let cx = app(call)?;
    let plugins = &cx.global::<Script>().plugins;
    Ok(plugins
        .iter()
        .any(|plugin| plugin.name == name && plugin.loaded))
}

/// For `import`, and for a function kept from before a reload: a plugin
/// put off until it is needed is loaded, when its module is wanted.
pub(crate) fn load_for_import(call: &mut Call<'_>, name: med_lisp::Symbol) -> Result<(), Error> {
    let name = name.name().to_string();
    // Read first, as a layout may: only loading needs to change the app.
    let cx = call.host::<gpui::App>()?;
    let waiting = cx
        .global::<Script>()
        .plugins
        .iter()
        .any(|plugin| plugin.name == name && plugin.put_off.is_some());
    if waiting {
        load_put_off(call, &name)?;
    }
    Ok(())
}
