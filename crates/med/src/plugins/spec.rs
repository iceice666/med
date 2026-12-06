//! What `use` is given: where a plugin is, and what to do with it.

use med_lisp::{Error, ErrorKind, Value};
use std::path::Path;

/// Where a plugin comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A directory on this computer, as it was written.
    Local(String),
    /// A repository on GitHub.
    GitHub { owner: String, repo: String },
    /// One of med's own examples.
    Med(String),
}

/// A plugin as `use` names it.
pub(crate) struct Spec {
    /// The first argument, as it was written.
    pub(crate) written: String,
    pub(crate) kind: Kind,
    /// `:ref`: a tag, branch or commit of a repository.
    pub(crate) git_ref: Option<String>,
    /// `:path`: the directory in it the plugin is in.
    pub(crate) path: Option<String>,
    /// `:entry`: the file that is run, `init.mlisp` if none is given.
    pub(crate) entry: Option<String>,
    /// `:disabled`: there, but not loaded.
    pub(crate) disabled: bool,
    /// `:config`: a function to call once it is loaded.
    pub(crate) config: Option<Value>,
    /// What it is loaded on, if not at once.
    pub(crate) lazy: Lazy,
}

/// What a plugin `use` puts off is loaded on, the first time: a command
/// run (`:on-command`), a file of a language entered (`:on-language`),
/// keys typed (`:on-key`, each a table and keys, as `bind` takes them).
#[derive(Clone, Debug, Default)]
pub(crate) struct Lazy {
    pub(crate) commands: Vec<String>,
    pub(crate) languages: Vec<String>,
    pub(crate) keys: Vec<(Value, String)>,
}

impl Lazy {
    pub(crate) fn is_empty(&self) -> bool {
        self.commands.is_empty() && self.languages.is_empty() && self.keys.is_empty()
    }
}

const OPTIONS: &str = "ref path entry disabled config on-command on-language on-key";

/// What `(use source :option value ...)` asks for.
pub(crate) fn parse(args: &[Value]) -> Result<Spec, Error> {
    let written = args
        .first()
        .ok_or_else(|| wrong("use: which plugin?"))?
        .as_str()
        .map_err(|_| {
            wrong(format!(
                "use: expected where the plugin is, got {}",
                args[0]
            ))
        })?
        .to_string();
    let kind = kind(&written)?;
    let mut spec = Spec {
        written,
        kind,
        git_ref: None,
        path: None,
        entry: None,
        disabled: false,
        config: None,
        lazy: Lazy::default(),
    };
    let mut options = args[1..].iter();
    while let Some(option) = options.next() {
        let Value::Keyword(option) = option else {
            return Err(wrong(format!(
                "use: expected an option such as :config, got {option}"
            )));
        };
        let option = option.name();
        let value = options
            .next()
            .ok_or_else(|| wrong(format!("use: expected a value for :{option}")))?;
        let text = || {
            value
                .as_str()
                .map(str::to_string)
                .map_err(|_| wrong(format!("use: :{option} is text, not {value}")))
        };
        match &*option {
            "ref" if matches!(spec.kind, Kind::Local(_)) => {
                return Err(wrong(format!(
                    "use: {} is a directory here, with no :ref",
                    spec.written
                )));
            }
            "ref" => spec.git_ref = Some(text()?),
            "path" | "entry" if matches!(spec.kind, Kind::Med(_)) => {
                return Err(wrong(format!(
                    "use: {} is one file of med's examples, with no :{option}",
                    spec.written
                )));
            }
            // A directory here is the user's own, as the init file is.
            "path" | "entry" if matches!(spec.kind, Kind::Local(_)) => {
                let text = Some(text()?);
                match &*option {
                    "path" => spec.path = text,
                    _ => spec.entry = text,
                }
            }
            "path" => spec.path = Some(inside(&text()?, &option)?),
            "entry" => spec.entry = Some(inside(&text()?, &option)?),
            "disabled" => spec.disabled = value.is_truthy(),
            "config" if value.arity().is_none() => {
                return Err(wrong(format!("use: :config is a function, not {value}")));
            }
            "config" => spec.config = Some(value.clone()),
            "on-command" => spec.lazy.commands.extend(names(value, &option)?),
            "on-language" => spec.lazy.languages.extend(names(value, &option)?),
            "on-key" => spec.lazy.keys.extend(keys(value)?),
            other => {
                return Err(wrong(format!("use: :{other} is not an option ({OPTIONS})")));
            }
        }
    }
    if spec.git_ref.is_none() {
        spec.git_ref = default_ref(&spec.kind);
    }
    Ok(spec)
}

/// A name, as text or a symbol, or a list of them.
fn names(value: &Value, option: &str) -> Result<Vec<String>, Error> {
    let one = |value: &Value| match value {
        Value::Symbol(name) => Ok(name.name().to_string()),
        Value::Str(_) if !value.as_str()?.is_empty() => Ok(value.as_str()?.to_string()),
        other => Err(wrong(format!(
            "use: :{option} is a name, or a list of names, not {other}"
        ))),
    };
    match value {
        Value::Pair(_) => value.to_vec()?.iter().map(one).collect(),
        one_value => Ok(vec![one(one_value)?]),
    }
}

/// Keys, as `'(normal "<Space>B")`, or a list of them.
fn keys(value: &Value) -> Result<Vec<(Value, String)>, Error> {
    let bad = || {
        wrong(format!(
            "use: :on-key is a table and keys, as '(normal \"<Space>B\"), or a list of them, not {value}"
        ))
    };
    let one = |value: &Value| match value.to_vec().ok().as_deref() {
        Some([table @ Value::Symbol(_), keys])
            if keys.as_str().is_ok_and(|keys| !keys.is_empty()) =>
        {
            Ok((table.clone(), keys.as_str()?.to_string()))
        }
        _ => Err(bad()),
    };
    let all = value.to_vec().map_err(|_| bad())?;
    match all.first() {
        Some(Value::Pair(_)) => all.iter().map(one).collect(),
        Some(_) => Ok(vec![one(value)?]),
        None => Err(bad()),
    }
}

/// The ref a plugin is installed for when `use` gives none: for med's
/// examples, the tag of this version, so they are the ones it was made
/// with; for others, the repository's default branch.
pub(crate) fn default_ref(kind: &Kind) -> Option<String> {
    match kind {
        Kind::Med(_) => Some(crate::defaults::release_ref()),
        Kind::Local(_) | Kind::GitHub { .. } => None,
    }
}

/// The directory in its repository a plugin is in: for med's examples,
/// `examples`, else what `:path` gives.
pub(crate) fn dir_in_repo(kind: &Kind, path: Option<&str>) -> Option<String> {
    match kind {
        Kind::Med(_) => Some("examples".to_string()),
        Kind::Local(_) | Kind::GitHub { .. } => path.map(str::to_string),
    }
}

/// The file of a plugin that is run: for med's examples, the one by its
/// name, else what `:entry` gives, or `init.mlisp`.
pub(crate) fn entry_name(kind: &Kind, entry: Option<&str>) -> String {
    match kind {
        Kind::Med(name) => format!("{name}.mlisp"),
        Kind::Local(_) | Kind::GitHub { .. } => entry.unwrap_or("init.mlisp").to_string(),
    }
}

/// Where `written` says a plugin is.
pub(crate) fn kind(written: &str) -> Result<Kind, Error> {
    if let Some(rest) = written.strip_prefix("gh:") {
        return match rest.split('/').collect::<Vec<_>>()[..] {
            [owner, repo] if is_github_name(owner) && is_github_name(repo) => Ok(Kind::GitHub {
                owner: owner.to_string(),
                repo: repo.to_string(),
            }),
            _ => Err(wrong(format!(
                "use: {written} is not gh:owner/repo (a ref is given with :ref, a directory with :path)"
            ))),
        };
    }
    if let Some(name) = written.strip_prefix("med:") {
        if !is_github_name(name) {
            return Err(wrong(format!("use: {written} is not med:name")));
        }
        return Ok(Kind::Med(name.to_string()));
    }
    if written.is_empty() {
        return Err(wrong("use: which plugin?"));
    }
    Ok(Kind::Local(written.to_string()))
}

/// Whether `name` can be a GitHub owner's or repository's: what is also
/// safe as the name of a directory.
fn is_github_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

/// A path in a plugin's directory, as `:path` or `:entry` gives it: with
/// no `./`, and never out of the directory.
fn inside(given: &str, option: &str) -> Result<String, Error> {
    use std::path::Component;
    let mut parts = Vec::new();
    for part in Path::new(given).components() {
        match part {
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(wrong(format!(
                    "use: :{option} {given} is not in the plugin's directory"
                )));
            }
        }
    }
    if parts.is_empty() {
        return Err(wrong(format!("use: :{option} {given:?} names nothing")));
    }
    Ok(parts.join("/"))
}

/// The name of a plugin whose entry declares no module: its directory's,
/// or its repository's, without `med-` in front.
pub(crate) fn plain_name(kind: &Kind, dir: Option<&Path>) -> String {
    let name = match (kind, dir) {
        (_, Some(dir)) => dir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        (Kind::GitHub { repo, .. }, None) => repo.clone(),
        (Kind::Med(name), None) => name.clone(),
        (Kind::Local(written), None) => written.clone(),
    };
    match name.strip_prefix("med-") {
        Some(rest) if !rest.is_empty() => rest.to_string(),
        _ => name,
    }
}

fn wrong(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Raised, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(source: &str) -> Vec<Value> {
        med_lisp::read(source).unwrap()
    }

    #[test]
    fn what_use_is_given() {
        let spec = parse(&read(
            r#""gh:someone/plugins" :ref "v1.2" :path "zen" :entry "zen.mlisp" :disabled true"#,
        ))
        .unwrap();
        assert_eq!(
            spec.kind,
            Kind::GitHub {
                owner: "someone".into(),
                repo: "plugins".into()
            }
        );
        assert_eq!(spec.git_ref.as_deref(), Some("v1.2"));
        assert_eq!(spec.path.as_deref(), Some("zen"));
        assert_eq!(spec.entry.as_deref(), Some("zen.mlisp"));
        assert!(spec.disabled);
        assert!(spec.config.is_none());

        let spec = parse(&read(r#""gh:a/b" :path "./zen/""#)).unwrap();
        assert_eq!(spec.path.as_deref(), Some("zen"));
        // A directory here is the user's: anywhere goes.
        let spec = parse(&read(r#""~/code" :path "../other""#)).unwrap();
        assert_eq!(spec.path.as_deref(), Some("../other"));

        let spec = parse(&read(
            r#""~/rss" :on-command ("rss.open" rss.toggle) :on-language zig
               :on-key (normal "<Space>B") :on-key ((normal "x") (visual "y"))"#,
        ))
        .unwrap();
        assert_eq!(spec.lazy.commands, ["rss.open", "rss.toggle"]);
        assert_eq!(spec.lazy.languages, ["zig"]);
        let keys: Vec<String> = spec
            .lazy
            .keys
            .iter()
            .map(|(table, keys)| format!("{table} {keys}"))
            .collect();
        assert_eq!(keys, ["normal <Space>B", "normal x", "visual y"]);
        assert!(parse(&read(r#""~/rss""#)).unwrap().lazy.is_empty());

        let spec = parse(&read(r#""med:picker""#)).unwrap();
        assert_eq!(spec.kind, Kind::Med("picker".into()));
        let spec = parse(&read(r#""~/code/med-mine""#)).unwrap();
        assert_eq!(spec.kind, Kind::Local("~/code/med-mine".into()));
        assert!(!spec.disabled);

        for (source, message) in [
            ("", "use: which plugin?"),
            ("mine", "use: expected where the plugin is, got mine"),
            (
                r#""gh:someone/med-zen@v1""#,
                "use: gh:someone/med-zen@v1 is not gh:owner/repo (a ref is given with :ref, a directory with :path)",
            ),
            (
                r#""gh:someone""#,
                "use: gh:someone is not gh:owner/repo (a ref is given with :ref, a directory with :path)",
            ),
            (r#""med:""#, "use: med: is not med:name"),
            (
                r#""~/mine" :ref "v1""#,
                "use: ~/mine is a directory here, with no :ref",
            ),
            (r#""~/mine" :config 5"#, "use: :config is a function, not 5"),
            (
                r#""gh:a/b" :path "../x""#,
                "use: :path ../x is not in the plugin's directory",
            ),
            (
                r#""gh:a/b" :entry "/etc/x""#,
                "use: :entry /etc/x is not in the plugin's directory",
            ),
            (r#""gh:a/b" :path ".""#, "use: :path \".\" names nothing"),
            (
                r#""gh:../..""#,
                "use: gh:../.. is not gh:owner/repo (a ref is given with :ref, a directory with :path)",
            ),
            (
                r#""gh:a b/c""#,
                "use: gh:a b/c is not gh:owner/repo (a ref is given with :ref, a directory with :path)",
            ),
            (r#""~/mine" :path"#, "use: expected a value for :path"),
            (r#""~/mine" :entry zen"#, "use: :entry is text, not zen"),
            (
                r#""~/mine" :on-key 5"#,
                "use: :on-key is a table and keys, as '(normal \"<Space>B\"), or a list of them, not 5",
            ),
            (
                r#""~/mine" :on-command 5"#,
                "use: :on-command is a name, or a list of names, not 5",
            ),
            (
                r#""~/mine" :lazy true"#,
                "use: :lazy is not an option (ref path entry disabled config on-command on-language on-key)",
            ),
            (
                r#""~/mine" "zen""#,
                "use: expected an option such as :config, got \"zen\"",
            ),
        ] {
            let error = parse(&read(source))
                .err()
                .unwrap_or_else(|| panic!("{source}"));
            assert_eq!(error.message, message, "{source}");
        }
    }

    #[test]
    fn a_plugin_without_a_module_is_named_after_its_directory() {
        let local = Kind::Local("~/code/med-mine".into());
        assert_eq!(
            plain_name(&local, Some(Path::new("/home/me/code/med-mine"))),
            "mine"
        );
        assert_eq!(plain_name(&local, Some(Path::new("/home/me/zen"))), "zen");
        assert_eq!(plain_name(&local, Some(Path::new("/home/me/med-"))), "med-");
        let github = Kind::GitHub {
            owner: "someone".into(),
            repo: "med-surround".into(),
        };
        assert_eq!(plain_name(&github, None), "surround");
        assert_eq!(plain_name(&Kind::Med("picker".into()), None), "picker");
    }
}
