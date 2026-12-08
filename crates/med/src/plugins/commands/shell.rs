//! `med plugin …` in a terminal: the `plugin.*` commands, with what they
//! list printed and the user asked there. Each runs to its end before it
//! returns, as there is no window to wait in.

use super::{
    Apply, FetchedAll, Listing, declared, fetch_all, install_jobs, install_listing, installed_jobs,
    known, nothing, pinned_updates, update_listing, wanted, write_fetched,
};
use crate::cli::Asked;
use crate::plugins::Plugin;
use crate::plugins::store::{Fetched, Job};
use crate::script::Script;
use gpui::App;
use std::collections::HashSet;

const INSTALL_HEADER: &str = "\
; These plugins are not installed, or not at the ref use gives.
; Their code can do anything the init file can: answer y to install
; them at the commits below.

";

const UPDATE_HEADER: &str = "\
; These plugins have changed. Their code can do anything the init
; file can: answer y to change to the commits below.

";

/// Fetch for `jobs`, checked out or not, and what each needs with
/// `follow`. Blocks.
fn fetch(jobs: Vec<Job>, check_out: bool, follow: bool, cx: &App) -> Result<FetchedAll, String> {
    let known = known(&jobs, cx)?;
    let local_examples = crate::plugins::examples_dir(cx).is_some();
    Ok(fetch_all(
        jobs,
        check_out,
        follow,
        known,
        local_examples,
        Asked::Shell,
    ))
}

/// Check out what was fetched and write it in the lockfile. Fails if
/// any plugin was not fetched, after writing down the others.
fn write(
    fetched: Vec<Result<Fetched, String>>,
    why: Apply,
    notes: Vec<String>,
    cx: &App,
) -> Result<String, String> {
    let failed = fetched.iter().any(Result::is_err);
    let (_, message) = write_fetched(fetched, why, notes, cx)?;
    if failed { Err(message) } else { Ok(message) }
}

/// `done`, but a failure if a plugin could not be fetched to be listed:
/// the others were done, and it was not.
fn failing(done: Result<String, String>, not_listed: &[String]) -> Result<String, String> {
    match (done, not_listed.last()) {
        (Ok(said), Some(error)) => Err(format!("{error}; {said}")),
        (done, _) => done,
    }
}

/// What to say when there is nothing to do for `name`: a failure if the
/// init file uses no plugin by that name.
fn nothing_to_do(name: &str, all: &str, one: &str, cx: &App) -> Result<String, String> {
    let (_, named) = declared(name, cx);
    let said = nothing(name, named, all, one);
    if name.is_empty() || named {
        Ok(said)
    } else {
        Err(said)
    }
}

/// `med plugin install [NAME]`: list the commits the plugins not yet
/// installed would be at, and install those if `ask`, given the list,
/// says so. With `yes`, install straight away, and what each needs.
pub(crate) fn install(
    name: &str,
    yes: bool,
    ask: impl FnOnce(&str) -> bool,
    cx: &App,
) -> Result<String, String> {
    let (wanted, _) = wanted(name, false, cx)?;
    if wanted.is_empty() {
        let all = "Every plugin from a repository is installed";
        return nothing_to_do(name, all, "is installed", cx);
    }
    let mut shown = Vec::new();
    let mut not_listed = Vec::new();
    if !yes && wanted.iter().any(|wanted| wanted.new) {
        let jobs = wanted.iter().map(|wanted| wanted.job.clone()).collect();
        let (fetched, _) = fetch(jobs, false, true, cx)?;
        let Listing {
            text,
            listed,
            failed,
        } = install_listing(fetched, INSTALL_HEADER);
        if let (true, Some(error)) = (listed.is_empty(), failed.last()) {
            return Err(error.clone());
        }
        if !ask(&text) {
            return Ok("Nothing installed".to_string());
        }
        shown = listed;
        not_listed = failed;
    }
    // What was listed is what is installed, even if a branch has moved
    // since.
    let (jobs, notes, follow) = install_jobs(wanted, &shown, yes, Asked::Shell);
    if jobs.is_empty() {
        return Err(notes.join("; "));
    }
    let (fetched, missing) = fetch(jobs, true, follow, cx)?;
    let mut notes = notes;
    notes.extend(missing);
    failing(write(fetched, Apply::Install, notes, cx), &not_listed)
}

/// `med plugin update [NAME]`: list what changed in the plugins since
/// the commits they are at, and change to it if `ask`, given the list,
/// says so. With `yes`, change straight away, and install what each
/// needs now.
pub(crate) fn update(
    name: &str,
    yes: bool,
    ask: impl FnOnce(&str) -> bool,
    cx: &App,
) -> Result<String, String> {
    let mut jobs = installed_jobs(name, cx)?;
    if jobs.is_empty() {
        let all = "No plugin from a repository is installed";
        return nothing_to_do(name, all, "is not installed", cx);
    }
    let mut not_listed = Vec::new();
    if !yes {
        let (fetched, _) = fetch(jobs.clone(), false, true, cx)?;
        let Listing {
            text,
            listed,
            failed,
        } = update_listing(fetched, UPDATE_HEADER);
        if listed.is_empty() {
            return match failed.last() {
                Some(error) => Err(error.clone()),
                None => Ok("Every plugin is up to date".to_string()),
            };
        }
        if !ask(&text) {
            return Ok("Nothing changed".to_string());
        }
        jobs = pinned_updates(jobs, &listed);
        not_listed = failed;
    }
    let (fetched, missing) = fetch(jobs, true, yes, cx)?;
    failing(write(fetched, Apply::Update, missing, cx), &not_listed)
}

/// `med plugin list`: each plugin the init file used, where it is from,
/// the commit it is at, and whether it loaded.
pub(crate) fn list(cx: &App) -> String {
    let mut seen = HashSet::new();
    let rows: Vec<[String; 4]> = cx
        .global::<Script>()
        .plugins
        .iter()
        .filter(|plugin| seen.insert((plugin.source.clone(), plugin.path.clone())))
        .map(|plugin| {
            let source = match &plugin.path {
                Some(path) => format!("{} :path {path}", plugin.source),
                None => plugin.source.clone(),
            };
            let commit = match (&plugin.sha, &plugin.git_ref) {
                (Some(sha), Some(git_ref)) => format!("{git_ref} {}", short(sha)),
                (Some(sha), None) => short(sha).to_string(),
                (None, _) => "-".to_string(),
            };
            [plugin.name.clone(), source, commit, state(plugin)]
        })
        .collect();
    if rows.is_empty() {
        return "The init file uses no plugin".to_string();
    }
    let width = |column: usize| {
        rows.iter()
            .map(|row| row[column].chars().count())
            .max()
            .unwrap_or_default()
    };
    let widths = [width(0), width(1), width(2)];
    rows.iter()
        .map(|row| {
            format!(
                "{:w0$}  {:w1$}  {:w2$}  {}",
                row[0],
                row[1],
                row[2],
                row[3],
                w0 = widths[0],
                w1 = widths[1],
                w2 = widths[2]
            )
            .trim_end()
            .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn short(sha: &str) -> &str {
    sha.get(..12).unwrap_or(sha)
}

/// Whether `plugin` is here and loaded, in a word or two.
fn state(plugin: &Plugin) -> String {
    let mut state = if !plugin.installed {
        "not installed".to_string()
    } else if !plugin.enabled {
        "disabled".to_string()
    } else if plugin.error.is_some() {
        "failed".to_string()
    } else if plugin.loaded {
        "loaded".to_string()
    } else {
        "not loaded".to_string()
    };
    if plugin.implicit {
        state.push_str(", needed by another");
    }
    state
}

/// `med plugin check`: what `:plugin.check` lists, and how many things
/// there are to look at.
pub(crate) fn check(cx: &App) -> (String, usize) {
    let report = crate::plugins::check::report(cx);
    (report.text, report.problems)
}
