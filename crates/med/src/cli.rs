//! The command line: what `med` is given in a shell. Parsed before GPUI
//! starts, so `--help`, `--version` and a mistake are answered with no
//! window and no display.

use clap::{Parser, Subcommand, ValueHint};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const AFTER_HELP: &str = "\
Environment: MED_FONT, MED_FONT_SIZE, MED_NO_LSP, MED_NO_PROJECT_ENV,
MED_NO_SESSION, MED_NO_RECOVERY, MED_CONFIG_DIR, MED_STATE_DIR,
MED_FOREGROUND.
--config-dir and --state-dir win over their variables.

With a med running, med opens the files in it, and exits: in the
window of their project, or a new one. With none, med starts one that
leaves the terminal. -n starts a med of its own; --foreground keeps it
in the terminal, with what goes wrong printed there.

-w waits until the files' tabs are closed, for git and others to read
what was written: EDITOR=\"med -w\". With no file named, it waits until
the window is closed.

Open a file at a line: med src/main.rs:12, med src/main.rs:12:5 (as a
compiler prints it), or med +12 src/main.rs.

med - reads what to edit from stdin, into a tab of no file, as in
git diff | med -; :w NAME writes it to a file.

After '--' every argument is a path as it is, even '-', '-n', '+12' or
'a:1': med -- -n

A command is only read as the first argument: to open a file named
doctor, plugin, config, install-cli or completions, give med ./doctor or
med -- doctor.

In med, :install_cli puts med on the shell's PATH; so does
med install-cli.";

/// `med [OPTIONS] [PATH]...`
#[derive(Parser, Debug, Default, PartialEq)]
#[command(
    name = "med",
    version,
    about = "A modal (vim-style) code editor",
    after_help = AFTER_HELP,
    // `med help` opens a file named help.
    disable_help_subcommand = true
)]
pub struct Cli {
    /// A project directory, files to open, or nothing for the current
    /// directory
    #[arg(value_name = "PATH", value_hint = ValueHint::AnyPath)]
    pub paths: Vec<PathBuf>,

    /// The paths after `--`: taken as they are, never as `+N` or
    /// `file:line`.
    #[arg(last = true, value_name = "PATH", hide = true, value_hint = ValueHint::AnyPath)]
    pub literal: Vec<PathBuf>,

    /// Run this ex command once the files are open, as if typed after
    /// ':' (-c vs, -c 42); may be given more than once
    #[arg(short = 'c', value_name = "CMD")]
    pub commands: Vec<String>,

    /// Start a med of its own, instead of opening the files in the one
    /// running (as --no-lsp, --no-session, --no-project-env and
    /// --config-dir do too)
    #[arg(short = 'n', long)]
    pub new_instance: bool,

    /// Wait until the files' tabs are closed, or with none named, the
    /// window (for EDITOR)
    #[arg(short = 'w', long)]
    pub wait: bool,

    /// Stay in the terminal until med quits, instead of leaving it (as
    /// MED_FOREGROUND)
    #[arg(long)]
    pub foreground: bool,

    /// For med's own use: listen for other meds, and open nothing until
    /// one sends what to, as a med leaving the terminal starts the one
    /// that stays.
    // Hidden from --help; completions list it all the same.
    #[arg(long, hide = true)]
    pub serve: bool,

    /// Start no language servers (as MED_NO_LSP)
    #[arg(long)]
    pub no_lsp: bool,

    /// Neither open nor keep the project's session (as MED_NO_SESSION)
    #[arg(long)]
    pub no_session: bool,

    /// Keep med's own environment instead of the login shell's and
    /// direnv's (as MED_NO_PROJECT_ENV)
    #[arg(long)]
    pub no_project_env: bool,

    /// Where the init file and themes are (as MED_CONFIG_DIR)
    #[arg(long, value_name = "DIR", value_hint = ValueHint::DirPath)]
    pub config_dir: Option<PathBuf>,

    /// Where sessions, undo history, unsaved changes, crash logs and plugins are kept (as MED_STATE_DIR)
    #[arg(long, value_name = "DIR", value_hint = ValueHint::DirPath)]
    pub state_dir: Option<PathBuf>,

    /// Something to do with no window, instead of opening files
    #[command(subcommand)]
    pub command: Option<Command>,
}

/// What med can do in a terminal, with no window: `med doctor` and the
/// others. Read only as the first argument.
#[derive(Subcommand, Debug, PartialEq)]
pub enum Command {
    /// Say what med finds: its directories, the init file, the plugins,
    /// git and curl, and the language servers of this directory's project
    Doctor,
    /// Install, update and list the plugins the init file uses
    #[command(subcommand)]
    Plugin(PluginCommand),
    /// Write the example configuration
    #[command(subcommand)]
    Config(ConfigCommand),
    /// Put med on the shell's PATH: link it into ~/.local/bin, or DIR
    InstallCli {
        /// Where to put the link
        #[arg(value_name = "DIR", value_hint = ValueHint::DirPath)]
        dir: Option<PathBuf>,
        /// Replace a med that is there already
        #[arg(long)]
        force: bool,
    },
    /// Print what makes SHELL complete med's options, commands and paths,
    /// for where the shell reads completions: med completions zsh >
    /// ~/.zfunc/_med
    Completions {
        #[arg(value_name = "SHELL")]
        shell: clap_complete::Shell,
    },
}

#[derive(Subcommand, Debug, PartialEq)]
pub enum PluginCommand {
    /// Install the plugins the init file uses that are not installed (or
    /// the one named): list the commits they would be at, then ask
    Install {
        name: Option<String>,
        /// Install without listing them first or asking
        #[arg(short, long)]
        yes: bool,
    },
    /// List what changed in the plugins from repositories (or the one
    /// named) since they were installed, then ask to change to it
    Update {
        name: Option<String>,
        /// Update without listing what changed first or asking
        #[arg(short, long)]
        yes: bool,
    },
    /// List the plugins the init file uses, and the commit each is at
    List,
    /// List what is wrong with the plugins, as :plugin.check does
    Check,
}

#[derive(Subcommand, Debug, PartialEq)]
pub enum ConfigCommand {
    /// Write an init file that uses med's examples, at this version's
    /// tag or REF, where the init file is looked for
    Install {
        #[arg(value_name = "REF")]
        git_ref: Option<String>,
        /// Overwrite the files that are there
        #[arg(long)]
        force: bool,
    },
}

/// Where the user asked for something: in med, after `:`, or in a
/// shell. What med tells them to type next is typed there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    Ex,
    Shell,
}

/// Read the command line, `args` with the program's name first. On an
/// error, or for `--help` and `--version`, what to print is in the error:
/// `error.exit()` prints it and exits, 2 for a mistake and 0 otherwise.
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Cli, clap::Error> {
    // macOS once gave an app started from Finder a `-psn_…` argument of
    // its own; one that still does must not stop med from starting.
    let cli = Cli::try_parse_from(
        args.into_iter()
            .filter(|arg| !arg.to_string_lossy().starts_with("-psn_")),
    )?;
    // A command opens no window to run `-c` in.
    if cli.command.is_some() && !cli.commands.is_empty() {
        let mut command = <Cli as clap::CommandFactory>::command();
        return Err(command.error(
            clap::error::ErrorKind::ArgumentConflict,
            "-c is for opening files, not with a command",
        ));
    }
    Ok(cli)
}

/// `path` from `cwd` if it is relative, with its links followed if it is
/// there.
pub fn absolute(path: &Path, cwd: &Path) -> PathBuf {
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    };
    path.canonicalize().unwrap_or(path)
}

/// A file to open, and where to put the cursor in it: 1-based, as
/// compilers and grep print them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileArg {
    pub path: PathBuf,
    pub line: Option<usize>,
    pub column: Option<usize>,
}

/// What a command line comes to: the project, the files and the commands
/// to run once they are open.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Start {
    pub root: PathBuf,
    pub files: Vec<FileArg>,
    pub commands: Vec<String>,
    /// What `-` read from stdin, to open in a tab of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdin: Option<String>,
}

impl Start {
    pub fn paths(&self) -> Vec<PathBuf> {
        self.files.iter().map(|file| file.path.clone()).collect()
    }
}

/// `+12`: the line the next file opens at.
fn plus_line(arg: &Path) -> Option<usize> {
    let digits = arg.to_str()?.strip_prefix('+')?;
    (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| digits.parse::<usize>().ok())
        .flatten()
        .map(|line| line.max(1))
}

/// `file:12`, `file:12:5`, and the same with a `:` after, as compilers
/// print them: the file and where in it. Only when there is no `file:12`,
/// and the file, or the directory it would be made in, is there.
fn with_position(arg: &Path, cwd: &Path) -> Option<FileArg> {
    if absolute(arg, cwd).symlink_metadata().is_ok() {
        return None;
    }
    let text = arg.to_str()?;
    let text = text.strip_suffix(':').unwrap_or(text);
    let number = |part: &str| {
        (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
            .then(|| part.parse::<usize>().ok())
            .flatten()
    };
    let (rest, last) = text.rsplit_once(':')?;
    let last = number(last)?;
    let (path, line, column) = match rest.rsplit_once(':') {
        Some((path, line)) if number(line).is_some() => (path, number(line)?, Some(last)),
        _ => (rest, last, None),
    };
    if path.is_empty() {
        return None;
    }
    let file = absolute(Path::new(path), cwd);
    let there = file.is_file() || (!file.exists() && file.parent().is_some_and(Path::is_dir));
    there.then_some(FileArg {
        path: file,
        line: Some(line.max(1)),
        column: column.map(|column| column.max(1)),
    })
}

impl Cli {
    /// Whether to start a med of its own: asked for, or with an option
    /// only a med starting can follow.
    pub fn new_instance(&self) -> bool {
        self.new_instance
            || self.no_lsp
            || self.no_session
            || self.no_project_env
            || self.config_dir.is_some()
    }

    /// Whether to stay in the terminal: asked for, or by MED_FOREGROUND.
    pub fn foreground(&self) -> bool {
        self.foreground || std::env::var_os("MED_FOREGROUND").is_some_and(|value| !value.is_empty())
    }

    /// The project root, the files to open and the commands to run: `med`
    /// (the current directory), `med dir`, or `med file...`. Relative
    /// paths are from `cwd`.
    pub fn project(&self, cwd: &Path) -> Start {
        let mut root = None;
        let mut files: Vec<FileArg> = Vec::new();
        let mut commands = Vec::new();
        let mut line = None;
        let parsed = self.paths.iter().map(|path| (path, true));
        let literal = self.literal.iter().map(|path| (path, false));
        for (arg, parse) in parsed.chain(literal) {
            // Read by `run`, not opened as a file.
            if parse && is_stdin(arg) {
                continue;
            }
            if parse && let Some(number) = plus_line(arg) {
                line = Some(number);
                continue;
            }
            if parse && let Some(file) = with_position(arg, cwd) {
                // The line it names wins over a `+N` before it.
                line = None;
                files.push(file);
                continue;
            }
            let path = absolute(arg, cwd);
            if path.is_dir() {
                root.get_or_insert(path);
            } else {
                files.push(FileArg {
                    path,
                    line: line.take(),
                    column: None,
                });
            }
        }
        // `+N` with no file after it: the line, in whatever is open.
        commands.extend(line.map(|line| line.to_string()));
        commands.extend(self.commands.iter().cloned());
        let root = root.unwrap_or_else(|| {
            // For a lone file, the repository it lives in makes a better
            // root than wherever the shell happened to be.
            files
                .first()
                .and_then(|file| med_git::Repo::discover(&file.path))
                .map(|repo| repo.root)
                .or_else(|| {
                    files
                        .first()
                        .and_then(|f| f.path.parent().map(PathBuf::from))
                })
                .unwrap_or_else(|| default_root(cwd))
        });
        Start {
            root,
            files,
            commands,
            stdin: None,
        }
    }

    /// Whether `-` is given, before any `--`: the text to edit is read
    /// from stdin. After `--`, `-` is a file of that name.
    pub fn reads_stdin(&self) -> bool {
        self.paths.iter().any(|path| is_stdin(path))
    }
}

fn is_stdin(arg: &Path) -> bool {
    arg.as_os_str() == "-"
}

/// The root when the command line names none: the current directory, unless
/// that is `/`, which is where Finder and `open` start an app bundle. Home
/// is what someone double-clicking med.app means; `med /` still opens `/`.
fn default_root(cwd: &Path) -> PathBuf {
    if cwd.parent().is_none()
        && let Some(home) = std::env::var_os("HOME").filter(|home| !home.is_empty())
    {
        return PathBuf::from(home);
    }
    cwd.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::error::ErrorKind;
    use std::fs;

    fn parse_str(args: &[&str]) -> Result<Cli, clap::Error> {
        parse(
            std::iter::once("med")
                .chain(args.iter().copied())
                .map(OsString::from),
        )
    }

    fn paths(args: &[&str]) -> Vec<PathBuf> {
        parse_str(args).unwrap().paths
    }

    #[test]
    fn reads_paths_and_options() {
        assert_eq!(parse_str(&[]).unwrap(), Cli::default());
        assert_eq!(
            paths(&["a.rs", "src", "b.rs"]),
            ["a.rs", "src", "b.rs"].map(PathBuf::from)
        );
        assert_eq!(
            parse_str(&["--no-lsp", "a.rs", "--no-session", "--config-dir", "conf"]).unwrap(),
            Cli {
                paths: vec![PathBuf::from("a.rs")],
                no_lsp: true,
                no_session: true,
                config_dir: Some(PathBuf::from("conf")),
                ..Cli::default()
            }
        );
        let cli = parse_str(&["--no-project-env", "--state-dir=st"]).unwrap();
        assert!(cli.no_project_env);
        assert_eq!(cli.state_dir, Some(PathBuf::from("st")));
        // `-` is stdin, read by `run`; after `--`, a file of that name.
        assert!(parse_str(&["a.rs", "-"]).unwrap().reads_stdin());
        assert!(!parse_str(&["a.rs"]).unwrap().reads_stdin());
        assert!(!parse_str(&["--", "-"]).unwrap().reads_stdin());
    }

    #[test]
    fn after_double_dash_everything_is_a_path() {
        let cli = parse_str(&["a.rs", "--", "-n", "--help", "--version", "+3"]).unwrap();
        assert_eq!(cli.paths, [PathBuf::from("a.rs")]);
        assert_eq!(
            cli.literal,
            ["-n", "--help", "--version", "+3"].map(PathBuf::from)
        );
    }

    #[test]
    fn an_unknown_option_is_refused() {
        // Before, these opened a new file by that name.
        for args in [
            &["--frob"][..],
            &["-q"],
            &["a.rs", "--wiat"],
            &["--no-lsp=yes"],
        ] {
            let error = parse_str(args).unwrap_err();
            assert_eq!(error.exit_code(), 2, "{args:?}");
            assert!(
                matches!(
                    error.kind(),
                    ErrorKind::UnknownArgument | ErrorKind::TooManyValues
                ),
                "{args:?}: {:?}",
                error.kind()
            );
        }
        // An option that needs a value, given none.
        let error = parse_str(&["--config-dir"]).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
    }

    #[test]
    fn help_and_version_are_answered() {
        for flag in ["--help", "-h"] {
            let error = parse_str(&["a.rs", flag]).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::DisplayHelp);
            assert_eq!(error.exit_code(), 0);
            let help = error.to_string();
            assert!(help.contains("--no-lsp"), "{help}");
            assert!(help.contains("med -- -n"), "{help}");
        }
        // As `med --version` printed before clap: name and version.
        let error = parse_str(&["--version"]).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::DisplayVersion);
        assert_eq!(
            error.to_string(),
            concat!("med ", env!("CARGO_PKG_VERSION"), "\n")
        );
        assert_eq!(
            parse_str(&["-V"]).unwrap_err().kind(),
            ErrorKind::DisplayVersion
        );
    }

    #[test]
    fn a_process_serial_number_is_ignored() {
        assert_eq!(parse_str(&["-psn_0_1234"]).unwrap(), Cli::default());
    }

    /// A scratch directory holding `proj/src/a.rs` and a file really
    /// named `proj/b:1`.
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("med-cli-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("proj/src")).unwrap();
            fs::write(dir.join("proj/src/a.rs"), "").unwrap();
            fs::write(dir.join("proj/b:1"), "").unwrap();
            Self(dir.canonicalize().unwrap())
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn start(args: &[&str], cwd: &Path) -> Start {
        parse_str(args).unwrap().project(cwd)
    }

    fn file(path: PathBuf, line: Option<usize>, column: Option<usize>) -> FileArg {
        FileArg { path, line, column }
    }

    fn plain(path: PathBuf) -> FileArg {
        file(path, None, None)
    }

    #[test]
    fn works_out_the_root_and_files() {
        let dir = Dir::new("root");
        let proj = dir.0.join("proj");
        let root_and_paths = |args: &[&str], cwd: &Path| {
            let start = start(args, cwd);
            (start.root.clone(), start.paths())
        };

        // Nothing: the current directory.
        assert_eq!(root_and_paths(&[], &proj), (proj.clone(), vec![]));
        // A directory and files, relative to where med was started; the
        // first directory is the root.
        assert_eq!(
            root_and_paths(&["src/a.rs", ".", "src", "new.rs"], &proj),
            (
                proj.clone(),
                vec![proj.join("src/a.rs"), proj.join("new.rs")]
            )
        );
        // A lone file outside any repository: its directory.
        assert_eq!(
            root_and_paths(&["proj/src/a.rs"], &dir.0),
            (proj.join("src"), vec![proj.join("src/a.rs")])
        );
        // `-` is stdin, no file, given once or twice; after `--`, a file.
        assert_eq!(root_and_paths(&["-", "-"], &proj), (proj.clone(), vec![]));
        assert_eq!(
            root_and_paths(&["src/a.rs", "-"], &proj),
            (proj.join("src"), vec![proj.join("src/a.rs")])
        );
        assert_eq!(
            root_and_paths(&["--", "-"], &proj),
            (proj.clone(), vec![proj.join("-")])
        );
    }

    #[test]
    fn opens_a_file_at_a_line_and_column() {
        let dir = Dir::new("position");
        let proj = dir.0.join("proj");
        let files = |args: &[&str]| start(args, &proj).files;
        let a = proj.join("src/a.rs");

        assert_eq!(files(&["src/a.rs:3"]), [file(a.clone(), Some(3), None)]);
        assert_eq!(
            files(&["src/a.rs:3:5"]),
            [file(a.clone(), Some(3), Some(5))]
        );
        // As a compiler or grep prints it, with a `:` after.
        assert_eq!(
            files(&["src/a.rs:3:5:"]),
            [file(a.clone(), Some(3), Some(5))]
        );
        assert_eq!(
            files(&["src/a.rs:0:0"]),
            [file(a.clone(), Some(1), Some(1))]
        );
        // A file not there yet, in a directory that is.
        assert_eq!(
            files(&["src/new.rs:7"]),
            [file(proj.join("src/new.rs"), Some(7), None)]
        );
        // A file really named so is that file.
        assert_eq!(files(&["b:1"]), [plain(proj.join("b:1"))]);
        // Not a position: no number, no file, or a directory.
        assert_eq!(files(&["src/a.rs:x"]), [plain(proj.join("src/a.rs:x"))]);
        assert_eq!(
            files(&["nowhere/x.rs:3"]),
            [plain(proj.join("nowhere/x.rs:3"))]
        );
        assert_eq!(files(&["src:3"]), [plain(proj.join("src:3"))]);
        // After `--`, as it is.
        assert_eq!(
            files(&["--", "src/a.rs:3"]),
            [plain(proj.join("src/a.rs:3"))]
        );
    }

    #[test]
    fn plus_a_number_is_the_line_of_the_next_file() {
        let dir = Dir::new("plus");
        let proj = dir.0.join("proj");
        let a = proj.join("src/a.rs");

        let got = start(&["+3", "src", "src/a.rs", "b:1"], &proj);
        assert_eq!(got.root, proj.join("src"));
        assert_eq!(
            got.files,
            [file(a.clone(), Some(3), None), plain(proj.join("b:1"))]
        );
        assert_eq!(got.commands, Vec::<String>::new());

        // With no file after it, it is run as `:3` on what is open, before
        // the commands given with `-c`.
        let got = start(&["-c", "vs", "src/a.rs", "+3", "-c", "2"], &proj);
        assert_eq!(got.files, [plain(a.clone())]);
        assert_eq!(got.commands, ["3", "vs", "2"]);

        // `+0` is the first line, as `:0` is.
        assert_eq!(
            start(&["+0", "src/a.rs"], &proj).files,
            [file(a.clone(), Some(1), None)]
        );
        // A line in the file's own name wins, and the `+N` is used up.
        let got = start(&["+3", "src/a.rs:5", "b:1"], &proj);
        assert_eq!(
            got.files,
            [file(a.clone(), Some(5), None), plain(proj.join("b:1"))]
        );
        assert_eq!(got.commands, Vec::<String>::new());

        // Not a number, or after `--`: a path.
        assert_eq!(start(&["+x"], &proj).files, [plain(proj.join("+x"))]);
        assert_eq!(start(&["--", "+3"], &proj).files, [plain(proj.join("+3"))]);
    }

    #[test]
    fn started_from_slash_opens_home() {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        assert_eq!(default_root(Path::new("/")), home);
        assert_eq!(default_root(Path::new("/tmp")), PathBuf::from("/tmp"));
    }

    #[test]
    fn a_command_is_only_the_first_argument() {
        let command = |args: &[&str]| parse_str(args).unwrap().command;
        assert_eq!(command(&["doctor"]), Some(Command::Doctor));
        assert_eq!(
            command(&["plugin", "install", "--yes"]),
            Some(Command::Plugin(PluginCommand::Install {
                name: None,
                yes: true
            }))
        );
        assert_eq!(
            command(&["install-cli", "~/bin", "--force"]),
            Some(Command::InstallCli {
                dir: Some(PathBuf::from("~/bin")),
                force: true
            })
        );
        assert_eq!(
            command(&["config", "install", "main"]),
            Some(Command::Config(ConfigCommand::Install {
                git_ref: Some("main".to_string()),
                force: false
            }))
        );
        assert_eq!(
            command(&["completions", "zsh"]),
            Some(Command::Completions {
                shell: clap_complete::Shell::Zsh
            })
        );
        assert_eq!(
            parse_str(&["completions", "tcsh"]).unwrap_err().kind(),
            ErrorKind::InvalidValue
        );
        // Options before it are still med's.
        let cli = parse_str(&["--config-dir", "conf", "plugin", "list"]).unwrap();
        assert_eq!(cli.command, Some(Command::Plugin(PluginCommand::List)));
        assert_eq!(cli.config_dir, Some(PathBuf::from("conf")));
        // Anywhere else, or written so, it is a file.
        assert_eq!(paths(&["./doctor"]), [PathBuf::from("./doctor")]);
        assert_eq!(
            parse_str(&["--", "doctor"]).unwrap().literal,
            [PathBuf::from("doctor")]
        );
        let cli = parse_str(&["a.rs", "doctor"]).unwrap();
        assert_eq!((cli.paths.len(), cli.command), (2, None));
        assert_eq!(paths(&["docter"]), [PathBuf::from("docter")]);
        assert_eq!(paths(&["help"]), [PathBuf::from("help")]);
    }

    #[test]
    fn options_only_a_new_med_follows_start_one() {
        let new = |args: &[&str]| parse_str(args).unwrap().new_instance();
        assert!(!new(&["a.rs"]));
        assert!(!new(&["--state-dir", "s", "a.rs"]));
        assert!(new(&["-n", "a.rs"]));
        assert!(new(&["--new-instance"]));
        assert!(new(&["--no-lsp"]));
        assert!(new(&["--no-session"]));
        assert!(new(&["--no-project-env"]));
        assert!(new(&["--config-dir", "c"]));
    }

    #[test]
    fn waiting_and_staying_are_options() {
        let cli = parse_str(&["-w", "a.rs"]).unwrap();
        assert!(cli.wait && !cli.foreground && !cli.serve);
        assert_eq!(cli.paths, [PathBuf::from("a.rs")]);
        let cli = parse_str(&["a.rs", "--wait", "--foreground"]).unwrap();
        assert!(cli.wait && cli.foreground);
        // Neither starts a med of its own: -w waits through the one running.
        assert!(!cli.new_instance());
        // How a med leaving the terminal starts the one that stays, not
        // for the user.
        assert!(parse_str(&["--serve"]).unwrap().serve);
        let help = parse_str(&["--help"]).unwrap_err().to_string();
        assert!(
            help.contains("--wait") && help.contains("--foreground"),
            "{help}"
        );
        assert!(!help.contains("--serve"), "{help}");
    }

    #[test]
    fn a_command_is_refused_with_c_or_unfinished() {
        let kind = |args: &[&str]| parse_str(args).unwrap_err().kind();
        assert_eq!(kind(&["-c", "vs", "doctor"]), ErrorKind::ArgumentConflict);
        assert_eq!(
            kind(&["plugin"]),
            ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
        );
        assert_eq!(kind(&["plugin", "nosuch"]), ErrorKind::InvalidSubcommand);
        assert_eq!(kind(&["doctor", "a.rs"]), ErrorKind::UnknownArgument);
    }
}
