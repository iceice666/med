//! `med doctor`, `med plugin …`, `med config install`, `med install-cli`
//! and `med completions`: what med does in a terminal, with no window. What
//! they find is printed on stdout, and what went wrong on stderr; the exit
//! code is 0 when it went well and 1 when not.

use crate::cli::{Asked, Cli, Command, ConfigCommand, PluginCommand};
use crate::{cli_install, defaults, env, plugins, script};
use gpui::App;
use std::io::{BufRead as _, IsTerminal as _, Write as _};
use std::path::{Path, PathBuf};

/// Do what `command` says, and give the exit code.
pub fn run(command: Command, args: Cli, cwd: PathBuf) -> i32 {
    match command {
        Command::InstallCli { dir, force } => install_cli(dir.as_deref(), force),
        Command::Config(ConfigCommand::Install { git_ref, force }) => {
            config_install(git_ref, force)
        }
        Command::Doctor => in_app(args, move |init, cx| doctor(&cwd, init, cx)),
        Command::Plugin(command) => in_app(args, move |_, cx| plugin(command, cx)),
        Command::Completions { shell } => {
            completions(shell, &mut std::io::stdout());
            0
        }
    }
}

/// What makes `shell` complete med's command line, written to `out`.
fn completions(shell: clap_complete::Shell, out: &mut dyn std::io::Write) {
    let mut command = <Cli as clap::CommandFactory>::command();
    clap_complete::generate(shell, &mut command, "med", out);
    // fish is given no values for a command's argument, only an option's:
    // with no files to stand in, the shells.
    if shell == clap_complete::Shell::Fish {
        use clap::ValueEnum as _;
        let shells = clap_complete::Shell::value_variants()
            .iter()
            .filter_map(|shell| Some(shell.to_possible_value()?.get_name().to_string()))
            .collect::<Vec<_>>();
        writeln!(
            out,
            "complete -c med -n \"__fish_med_using_subcommand completions\" -f -a \"{}\"",
            shells.join(" ")
        )
        .ok();
    }
}

/// `writeln!` to a `String`, which cannot fail.
macro_rules! line {
    ($out:expr, $($arg:tt)*) => {{
        use std::fmt::Write as _;
        writeln!($out, $($arg)*).ok();
    }};
}

/// Print what was done, or what went wrong, and give the exit code.
fn said(result: Result<String, String>) -> i32 {
    match result {
        Ok(message) => {
            println!("{message}");
            0
        }
        Err(message) => {
            eprintln!("med: {message}");
            1
        }
    }
}

fn install_cli(dir: Option<&Path>, force: bool) -> i32 {
    let Some(program) = cli_install::program() else {
        return said(Err("Cannot tell where this med is".to_string()));
    };
    // The shell's PATH is the one to be on, and this is it.
    let path = std::env::var_os("PATH");
    let (dir, looked_up) = match dir {
        Some(dir) => (cli_install::expand_dir(&dir.to_string_lossy()), None),
        // As :install_cli: a med on PATH already is enough, unless a
        // directory is named.
        None => match cli_install::default_dir() {
            Some(dir) => (dir, path.as_deref()),
            None => return said(Err("HOME is not set: give a directory".to_string())),
        },
    };
    let result = cli_install::install(&program, &dir, force, looked_up);
    let message = cli_install::message(&result, &program, path.as_deref(), Asked::Shell);
    said(match result {
        Ok(_) => Ok(message),
        Err(_) => Err(message),
    })
}

fn config_install(git_ref: Option<String>, force: bool) -> i32 {
    let Some(dir) = crate::config_dir() else {
        return said(Err(
            "There is no configuration directory: set MED_CONFIG_DIR".to_string(),
        ));
    };
    let git_ref = git_ref.unwrap_or_else(defaults::release_ref);
    eprintln!(
        "Downloading the example configuration from github.com/{}@{git_ref}",
        defaults::REPOSITORY
    );
    let source = defaults::Source::GitHub(git_ref);
    said(
        match defaults::install_default_config(&dir, &source, force) {
            Ok(()) => Ok(format!(
                "Wrote the example configuration to {}\n\
                 Its plugins are not installed yet: med plugin install",
                dir.display()
            )),
            Err(error) => Err(defaults::install_error(
                &dir,
                &source,
                force,
                error,
                Asked::Shell,
            )),
        },
    )
}

/// Start GPUI with no window, run the init file, and then `f` with the
/// init file run, if there was one. Never returns: med exits with the
/// code `f` gives.
fn in_app(args: Cli, f: impl FnOnce(Option<PathBuf>, &mut App) -> i32 + 'static) -> i32 {
    gpui::application()
        .with_assets(gpui::assets::Assets)
        // No Dock icon on macOS, and no display needed on Linux.
        .with_windowing(gpui::WindowingRequest::Headless)
        .run(move |cx| {
            crate::init(cx);
            crate::configure(&args, cx);
            crate::load_themes(cx);
            let init = script::load_init(cx);
            let code = f(init, cx);
            std::io::stdout().flush().ok();
            std::io::stderr().flush().ok();
            // Quitting the app may not return here on every platform.
            std::process::exit(code);
        });
    1
}

fn plugin(command: PluginCommand, cx: &mut App) -> i32 {
    // Not asked, as nothing can be typed here: nothing is done, and that
    // is a failure, for a script to see.
    let not_asked = std::cell::Cell::new(false);
    let result = match command {
        PluginCommand::Install { name, yes } => plugins::shell::install(
            name.as_deref().unwrap_or_default(),
            yes,
            |listed| ask(listed, "med plugin install --yes", &not_asked),
            cx,
        ),
        PluginCommand::Update { name, yes } => plugins::shell::update(
            name.as_deref().unwrap_or_default(),
            yes,
            |listed| ask(listed, "med plugin update --yes", &not_asked),
            cx,
        ),
        PluginCommand::List => Ok(plugins::shell::list(cx)),
        PluginCommand::Check => {
            let (text, problems) = plugins::shell::check(cx);
            print!("{text}");
            match problems {
                0 => Ok("No problem found with the plugins".to_string()),
                1 => Err("1 thing to look at".to_string()),
                n => Err(format!("{n} things to look at")),
            }
        }
    };
    match result {
        Ok(message) if not_asked.get() => said(Err(message)),
        result => said(result),
    }
}

/// Print `listed`, and ask whether to go on. Not asked, and no, when
/// nothing can be typed here: then `not_asked` is set, and `yes` says
/// what goes on without asking.
fn ask(listed: &str, yes: &str, not_asked: &std::cell::Cell<bool>) -> bool {
    print!("{listed}");
    if !std::io::stdin().is_terminal() {
        eprintln!("Not asked, as nothing can be typed here: {yes} goes on without asking");
        not_asked.set(true);
        return false;
    }
    print!("Go on? [y/N] ");
    std::io::stdout().flush().ok();
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer).ok();
    matches!(answer.trim(), "y" | "Y" | "yes" | "Yes")
}

/// `med doctor`: fails if the init file stopped part way.
fn doctor(cwd: &Path, init: Option<PathBuf>, cx: &mut App) -> i32 {
    let (report, stopped) = doctor_report(cwd, init.as_deref(), cx);
    print!("{report}");
    if stopped { 1 } else { 0 }
}

/// Where med looks for things and what it finds there, and whether the
/// init file `init`, run, stopped part way.
pub(crate) fn doctor_report(cwd: &Path, init: Option<&Path>, cx: &App) -> (String, bool) {
    let mut out = String::new();
    let shown = |dir: Option<PathBuf>| match dir {
        Some(dir) => dir.display().to_string(),
        None => "none: HOME is not set".to_string(),
    };
    line!(out, "med {}", env!("CARGO_PKG_VERSION"));
    line!(out, "configuration  {}", shown(crate::config_dir()));
    line!(out, "state          {}", shown(crate::state_dir()));
    let stopped = script::init_stopped(cx);
    match &init {
        Some(path) if stopped => line!(out, "init file      {} (stopped part way)", path.display()),
        Some(path) => line!(out, "init file      {}", path.display()),
        None => line!(out, "init file      none: med config install writes one"),
    }
    for message in &cx.global::<script::Script>().init_messages {
        line!(out, "  {message}");
    }
    let (_, problems) = plugins::shell::check(cx);
    let mut seen = std::collections::HashSet::new();
    let used = cx
        .global::<script::Script>()
        .plugins
        .iter()
        .filter(|plugin| seen.insert(&plugin.source))
        .count();
    let plugins = match problems {
        0 => format!("{used} used, no problem found"),
        n => format!("{used} used, {n} to look at: med plugin check"),
    };
    line!(out, "plugins        {plugins}");
    // Looked for as the project in this directory would: in the login
    // shell's and direnv's environment.
    let project_env = if cx.global::<crate::Settings>().project_env {
        let loaded = env::load(cwd);
        for problem in &loaded.problems {
            line!(out, "  {problem}");
        }
        loaded.env
    } else {
        env::ProjectEnv::inherited()
    };
    let found = |program: &str| match project_env.find_program(program) {
        Some(path) => path.display().to_string(),
        None => "not found".to_string(),
    };
    line!(out, "git            {}", found("git"));
    line!(out, "curl           {}", found("curl"));
    line!(out, "language servers in {}:", cwd.display());
    let mut missing = Vec::new();
    for server in crate::lsp_config::servers(cx) {
        match project_env.find_program(&server.command) {
            Some(path) => {
                let off = if server.enabled { "" } else { " (turned off)" };
                line!(out, "  {:20} {}{off}", server.name, path.display());
            }
            None => missing.push(server.name.to_string()),
        }
    }
    if !missing.is_empty() {
        line!(out, "  not found: {}", missing.join(" "));
    }
    (out, stopped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap_complete::Shell;

    fn completed(shell: Shell) -> String {
        let mut out = Vec::new();
        completions(shell, &mut out);
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn completions_have_the_options_and_commands() {
        for shell in [Shell::Bash, Shell::Zsh, Shell::Fish] {
            let script = completed(shell);
            for option in ["wait", "foreground", "no-lsp"] {
                let option = match shell {
                    Shell::Fish => format!("-l {option}"),
                    _ => format!("--{option}"),
                };
                assert!(script.contains(&option), "{shell}: no {option}");
            }
            for command in ["doctor", "install-cli", "completions"] {
                assert!(script.contains(command), "{shell}: no {command}");
            }
        }
        assert!(completed(Shell::Fish).contains("completions\" -f -a \"bash "));
        // Paths are completed as files, directories as directories.
        let zsh = completed(Shell::Zsh);
        assert!(zsh.contains("_files"), "{zsh}");
        assert!(zsh.contains("_files -/"), "{zsh}");
    }
}
