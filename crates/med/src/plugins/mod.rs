//! Plugins: a directory of programs, declared with `use` in the init
//! file. Its entry file is run as `load` runs one, after what its
//! `module` form says of it is read without running anything.

mod spec;

use crate::script::{self, Script, app};
use med_lisp::{Arity, Call, Error, ErrorKind, Header, Interp, Value};
use spec::Kind;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// A plugin `use` was given since the init file was last run.
pub(crate) struct Plugin {
    /// The name of its module, or of its directory if it declares none.
    pub(crate) name: String,
    /// Where it is, as `use` was given it.
    pub(crate) source: String,
    pub(crate) git_ref: Option<String>,
    /// Whether it is on this computer.
    pub(crate) installed: bool,
    /// Not `:disabled`.
    pub(crate) enabled: bool,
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
}

impl Plugin {
    fn to_value(&self) -> Value {
        let text = |text: &Option<String>| text.as_deref().map_or(Value::Nil, Value::from);
        let fields = [
            ("name", Value::from(self.name.as_str())),
            ("source", Value::from(self.source.as_str())),
            ("ref", text(&self.git_ref)),
            // Known once plugins are kept in a repository's clone.
            ("sha", Value::Nil),
            ("installed", Value::from(self.installed)),
            ("enabled", Value::from(self.enabled)),
            ("loaded", Value::from(self.loaded)),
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
    // ((:name :source :ref :sha :installed :enabled :loaded :error :load-ms) ...).
    interp.define_native("plugins", 0, |call, _| {
        let cx = call.host::<gpui::App>()?;
        let plugins = &cx.global::<Script>().plugins;
        Ok(Value::list(plugins.iter().map(Plugin::to_value)))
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
        name: spec::plain_name(&spec.kind, None),
        source: spec.written.clone(),
        git_ref: spec.git_ref.clone(),
        installed: false,
        enabled: !spec.disabled,
        loaded: false,
        error: None,
        load_ms: None,
        entry: None,
        running: false,
    };
    let cx = app(call)?;
    let Kind::Local(given) = &spec.kind else {
        // Nothing is downloaded yet: a plugin from elsewhere is only
        // named.
        script::tell(cx, format!("{} is not installed", spec.written));
        cx.global_mut::<Script>().plugins.push(plugin);
        return Ok(Value::Nil);
    };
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
    plugin.installed = true;
    let entry = dir.join(spec.entry.as_deref().unwrap_or("init.mlisp"));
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
    let canonical = std::fs::canonicalize(&entry).unwrap_or_else(|_| entry.clone());
    plugin.entry = Some(canonical.clone());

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
    plugin.running = true;
    plugins.push(plugin);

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

fn shown(path: &Path) -> String {
    crate::workspace::tilde(&path.display().to_string())
}
