//! The command line: what `med` is given in a shell. Parsed before GPUI
//! starts, so `--help`, `--version` and a mistake are answered with no
//! window and no display.

use clap::Parser;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const AFTER_HELP: &str = "\
Environment: MED_FONT, MED_FONT_SIZE, MED_NO_LSP, MED_NO_PROJECT_ENV,
MED_NO_SESSION, MED_CONFIG_DIR, MED_STATE_DIR. --config-dir and
--state-dir win over their variables.

To open a file whose name starts with '-', put it after '--': med -- -n

In med, :install_cli puts med on the shell's PATH.";

/// `med [OPTIONS] [PATH]...`
#[derive(Parser, Debug, Default, PartialEq)]
#[command(
    name = "med",
    version,
    about = "A modal (vim-style) code editor",
    after_help = AFTER_HELP
)]
pub struct Cli {
    /// A project directory, files to open, or nothing for the current
    /// directory
    #[arg(value_name = "PATH")]
    pub paths: Vec<PathBuf>,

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
    #[arg(long, value_name = "DIR")]
    pub config_dir: Option<PathBuf>,

    /// Where sessions, undo history and plugins are kept (as MED_STATE_DIR)
    #[arg(long, value_name = "DIR")]
    pub state_dir: Option<PathBuf>,
}

/// Read the command line, `args` with the program's name first. On an
/// error, or for `--help` and `--version`, what to print is in the error:
/// `error.exit()` prints it and exits, 2 for a mistake and 0 otherwise.
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Cli, clap::Error> {
    // macOS once gave an app started from Finder a `-psn_…` argument of
    // its own; one that still does must not stop med from starting.
    Cli::try_parse_from(
        args.into_iter()
            .filter(|arg| !arg.to_string_lossy().starts_with("-psn_")),
    )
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

impl Cli {
    /// The project root and the files to open: `med` (the current
    /// directory), `med dir`, or `med file...`. Relative paths are from
    /// `cwd`.
    pub fn project(&self, cwd: &Path) -> (PathBuf, Vec<PathBuf>) {
        let mut root = None;
        let mut files = Vec::new();
        for path in self.paths.iter().map(|path| absolute(path, cwd)) {
            if path.is_dir() {
                root.get_or_insert(path);
            } else {
                files.push(path);
            }
        }
        let root = root.unwrap_or_else(|| {
            // For a lone file, the repository it lives in makes a better
            // root than wherever the shell happened to be.
            files
                .first()
                .and_then(|file| med_git::Repo::discover(file))
                .map(|repo| repo.root)
                .or_else(|| files.first().and_then(|f| f.parent().map(PathBuf::from)))
                .unwrap_or_else(|| default_root(cwd))
        });
        (root, files)
    }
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
        // A lone `-` is a path, for now (plans/cli.md D6).
        assert_eq!(paths(&["-"]), [PathBuf::from("-")]);
    }

    #[test]
    fn after_double_dash_everything_is_a_path() {
        assert_eq!(
            paths(&["a.rs", "--", "-n", "--help", "--version"]),
            ["a.rs", "-n", "--help", "--version"].map(PathBuf::from)
        );
    }

    #[test]
    fn an_unknown_option_is_refused() {
        // Before, these opened a new file by that name.
        for args in [
            &["--frob"][..],
            &["-n"],
            &["a.rs", "--wait"],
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

    #[test]
    fn works_out_the_root_and_files() {
        let dir = std::env::temp_dir().join(format!("med-cli-args-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("proj/src")).unwrap();
        fs::write(dir.join("proj/src/a.rs"), "").unwrap();
        let dir = dir.canonicalize().unwrap();
        let proj = dir.join("proj");
        let project = |args: &[&str], cwd: &Path| parse_str(args).unwrap().project(cwd);

        // Nothing: the current directory.
        assert_eq!(project(&[], &proj), (proj.clone(), vec![]));
        // A directory and files, relative to where med was started; the
        // first directory is the root.
        assert_eq!(
            project(&["src/a.rs", ".", "src", "new.rs"], &proj),
            (
                proj.clone(),
                vec![proj.join("src/a.rs"), proj.join("new.rs")]
            )
        );
        // A lone file outside any repository: its directory.
        assert_eq!(
            project(&["proj/src/a.rs"], &dir),
            (proj.join("src"), vec![proj.join("src/a.rs")])
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn started_from_slash_opens_home() {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        assert_eq!(default_root(Path::new("/")), home);
        assert_eq!(default_root(Path::new("/tmp")), PathBuf::from("/tmp"));
    }
}
