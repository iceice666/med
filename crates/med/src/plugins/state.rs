//! `state.json`, in the plugins directory: what is this computer's alone,
//! and so not in the lockfile that goes with the init file. Which plugins
//! are turned off, the commits each was at before, to go back to, and
//! what searches found lately.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// How many commits a plugin was at before are kept, to go back to.
const KEPT: usize = 5;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct State {
    /// The plugins turned off with `plugin.disable`, by name.
    #[serde(default)]
    pub(crate) disabled: Vec<String>,
    /// The commits each plugin was at before, the last last, by
    /// [`key`].
    #[serde(default)]
    pub(crate) history: BTreeMap<String, Vec<Before>>,
    /// The plugins the last `plugin.update!` changed, by [`key`]: what
    /// `plugin.rollback` takes back when it is given none.
    #[serde(default)]
    pub(crate) last_update: Vec<String>,
    /// What GitHub answered each search with lately, by the words
    /// searched for: it is asked only so many times a minute.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) searches: BTreeMap<String, Searched>,
}

/// What a search found, and when, in seconds since 1970.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Searched {
    pub(crate) at: u64,
    pub(crate) found: Vec<super::search::Found>,
}

/// A commit a plugin was at, and the ref it was installed for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Before {
    pub(crate) sha: String,
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    pub(crate) git_ref: Option<String>,
}

/// How a plugin is known here: its source, and the path in it.
pub(crate) fn key(source: &str, path: Option<&str>) -> String {
    match path {
        Some(path) => format!("{source}#{path}"),
        None => source.to_string(),
    }
}

impl State {
    pub(crate) fn is_disabled(&self, name: &str) -> bool {
        self.disabled.iter().any(|disabled| disabled == name)
    }

    /// Turn the plugin called `name` off, or on again.
    pub(crate) fn set_disabled(&mut self, name: &str, disabled: bool) {
        self.disabled.retain(|other| other != name);
        if disabled {
            self.disabled.push(name.to_string());
            self.disabled.sort();
        }
    }

    /// Remember that the plugin `key` was at `before`, before another.
    pub(crate) fn push(&mut self, key: &str, before: Before) {
        let all = self.history.entry(key.to_string()).or_default();
        all.retain(|other| other.sha != before.sha);
        all.push(before);
        if all.len() > KEPT {
            all.remove(0);
        }
    }

    /// The commit the plugin `key` was at before the one it is at.
    pub(crate) fn previous(&self, key: &str) -> Option<&Before> {
        self.history.get(key)?.last()
    }

    /// Forget the commit [`State::previous`] gave: it is gone back to.
    pub(crate) fn pop(&mut self, key: &str) {
        if let Some(shas) = self.history.get_mut(key) {
            shas.pop();
            if shas.is_empty() {
                self.history.remove(key);
            }
        }
    }

    /// Forget the plugin `key`, called `name`, taken away.
    pub(crate) fn forget(&mut self, key: &str, name: &str) {
        self.history.remove(key);
        self.last_update.retain(|other| other != key);
        self.disabled.retain(|other| other != name);
    }
}

pub(crate) fn path_in(store: &Path) -> PathBuf {
    store.join("state.json")
}

/// The state kept in the plugins directory `store`: none if there is
/// none. One that cannot be read is a mistake, not to be written over.
pub(crate) fn read(store: &Path) -> Result<State, String> {
    let path = path_in(store);
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

pub(crate) fn write(store: &Path, state: &State) -> Result<(), String> {
    let path = path_in(store);
    let mut text = serde_json::to_string_pretty(state).map_err(|error| error.to_string())?;
    text.push('\n');
    super::lock::write_text(&path, &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_is_kept_as_it_was_written() {
        let dir = std::env::temp_dir().join(format!("med-plugin-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(read(&dir).unwrap(), State::default());

        let mut state = State::default();
        state.set_disabled("zen", true);
        state.set_disabled("rss", true);
        state.set_disabled("zen", false);
        assert!(state.is_disabled("rss") && !state.is_disabled("zen"));
        let zen = key("gh:a/plugins", Some("zen"));
        assert_eq!(zen, "gh:a/plugins#zen");
        let before = |sha: &str| Before {
            sha: sha.into(),
            git_ref: (sha == "6").then(|| "v6".to_string()),
        };
        for sha in ["1", "2", "3", "4", "5", "6", "2"] {
            state.push(&zen, before(sha));
        }
        // The last five, each once, the last last.
        let shas: Vec<&str> = state.history[&zen].iter().map(|b| b.sha.as_str()).collect();
        assert_eq!(shas, ["3", "4", "5", "6", "2"]);
        assert_eq!(state.previous(&zen), Some(&before("2")));
        state.pop(&zen);
        assert_eq!(state.previous(&zen), Some(&before("6")));
        state.last_update = vec![zen.clone()];
        write(&dir, &state).unwrap();
        assert_eq!(read(&dir).unwrap(), state);

        state.set_disabled("zen", true);
        state.forget(&zen, "zen");
        assert_eq!(state.previous(&zen), None);
        assert!(state.last_update.is_empty());
        assert!(!state.is_disabled("zen"));

        std::fs::write(path_in(&dir), "{").unwrap();
        assert!(read(&dir).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
