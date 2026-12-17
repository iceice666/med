//! med — a modal editor built on GPUI.

mod atomic;
pub mod buffer_api;
pub mod cli;
pub mod cli_install;
mod cmdline;
pub mod commands;
pub mod crash;
mod curl_http;
pub mod defaults;
pub mod editor;
pub mod env;
mod github;
pub mod help;
pub mod host;
pub mod instance;
pub mod keymap;
pub mod lsp;
pub mod lsp_config;
pub mod lsp_watch;
mod pane;
pub mod panel;
mod places;
mod plugins;
mod preview_images;
mod projects;
mod recovery;
pub mod script;
pub mod search;
mod session;
pub mod snippet;
pub mod structural;
mod subcommands;
pub mod syntax;
pub mod terminal;
#[cfg(test)]
mod tests;
mod text_view;
pub mod theme;
pub mod undo_file;
pub mod user_panel;
mod waiting;
pub mod workspace;

use commands::RunCommand;
use gpui::component::{ActiveTheme as _, TitleBar};
use gpui::*;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;
use workspace::Workspace;

#[derive(Clone)]
pub struct Settings {
    /// Editor font; the theme's monospace font when unset.
    pub font_family: Option<SharedString>,
    /// The size of the text in a file: the editor's, the terminal's where
    /// it has none of its own, and of what shows a file's text, its
    /// Markdown preview and the popups over it.
    pub font_size: f32,
    /// The size of the rest: tabs, bars, panels, the window's chrome, and
    /// what is laid out by it; the theme's when unset.
    pub ui_font_size: Option<f32>,
    /// The height of a row of text, as a multiple of the font size.
    pub line_height: f32,
    /// How heavy the text is drawn; bold text is drawn at 700 whatever this is.
    pub font_weight: FontWeight,
    /// OpenType features, as a tag and its value: `("ss01", 1)` for a
    /// stylistic set, `("calt", 0)` to turn ligatures off.
    pub font_features: Vec<(String, u32)>,
    /// Ligatures (`calt` and `liga`); off, they are turned off over what
    /// `font_features` says of them.
    pub ligatures: bool,
    /// Fonts to look in, in turn, for the characters the font has not got:
    /// CJK, symbols.
    pub font_fallbacks: Vec<SharedString>,
    /// The terminal's font; the editor's when unset.
    pub terminal_font_family: Option<SharedString>,
    /// The terminal's font size; the editor's when unset.
    pub terminal_font_size: Option<f32>,
    /// The height of a row in the terminal, as `line_height`.
    pub terminal_line_height: f32,
    /// Where a terminal opens: in a pane split off this way from the one
    /// being edited, or as a tab of that pane for `None`.
    pub(crate) terminal_split: Option<pane::Axis>,
    /// Start language servers for opened files.
    pub lsp: bool,
    /// How long a key that is a binding by itself waits to become a longer
    /// one (`space` before `space f`), vim's `timeoutlen`; `None` to wait
    /// for the next key however long it takes.
    pub key_timeout: Option<Duration>,
    /// Have the language server format a file before it is written.
    pub format_on_save: bool,
    /// The kinds of code action the language servers make of a file
    /// before it is written, as `source.organizeImports`, in this order.
    pub code_actions_on_save: Vec<String>,
    /// Columns to an indent and a tab stop, over what each file's language
    /// and its own indentation say; `None` to go by those.
    pub tab_width: Option<usize>,
    /// Number the lines by how far each is from the cursor's, as vim's
    /// `relativenumber` with `number`: the cursor's line keeps its own.
    pub relative_number: bool,
    /// Lines kept between the cursor and the top and bottom of the view,
    /// vim's `scrolloff`; as many as fit where the view is shorter.
    pub scroll_off: usize,
    /// The cells `gq` and `gw` leave a line at most, vim's `textwidth`.
    pub text_width: usize,
    /// Mark the cursor's line, vim's `cursorline`.
    pub cursor_line: bool,
    /// Display columns to mark down the view, counted from 1, vim's
    /// `colorcolumn`: a line not to write past.
    pub color_columns: Vec<usize>,
    /// Lines longer than the view go on to the next row of it, at any
    /// character, rather than off its right edge: vim's `wrap`.
    pub wrap: bool,
    /// Show what the language server says inline of the text, a type or
    /// a parameter's name, where lines do not wrap.
    pub inlay_hints: bool,
    /// Show after a line what the language server has to run or to list
    /// there, its code lenses, where lines do not wrap.
    pub code_lens: bool,
    /// Draw each token as the language server tells what it is, over what
    /// the syntax tree makes of it.
    pub semantic_tokens: bool,
    /// Draw a color written in the text in that color, where the
    /// language server finds any.
    pub document_colors: bool,
    /// While typing in a part of the text that the language server says
    /// is to be the same as another, as the two tags of an element, have
    /// the other follow.
    pub linked_editing: bool,
    /// Have the language server set right what was just typed, after the
    /// characters it names: the indent of a line after `}` or a new line.
    pub format_on_type: bool,
    /// Draw a line down each step of the lines' indents, vim's
    /// indent-blankline.
    pub indent_guides: bool,
    /// Mark spaces with `·` and tabs with `→`, faint, so the two can be
    /// told apart: vim's `list`. No-break spaces are `␣`, full-width
    /// ones `□`.
    pub whitespace: bool,
    /// Keep the first lines of the functions and types the top of the
    /// view is in standing at its top, VS Code's sticky scroll.
    pub sticky_scroll: bool,
    /// Read the code of other languages in a file as code of those
    /// languages: a block of Rust in a Markdown file, the script of an
    /// HTML file. Off, all of a file is of its one language.
    pub injections: bool,
    /// Mark beside each line what changed from the file as it is at
    /// HEAD: lines added, changed, or taken out.
    pub git_gutter: bool,
    /// The colors: `theme.rs`.
    pub theme: theme::ThemeChoice,
    /// Keep each file's undo history when it is saved, and take it up
    /// when it is opened again: vim's `undofile`.
    pub undo_file: bool,
    /// Where those histories are kept. `None` to keep none.
    pub undo_dir: Option<PathBuf>,
    /// Keep each file's unsaved changes on disk, to take up after a crash:
    /// `recovery.rs`.
    pub recovery: bool,
    /// How long the text is to stay as it is before it is kept.
    pub recovery_delay: std::time::Duration,
    /// Files larger than this, in bytes, have none kept.
    pub recovery_max_size: usize,
    /// Where they are kept. `None` to keep none.
    pub recovery_dir: Option<PathBuf>,
    /// Work out each project's environment (login shell, direnv) for its
    /// language servers and programs, rather than use med's own.
    pub project_env: bool,
    /// Where each project's session is kept: the panes and files it had
    /// open, written when med quits. `None` to keep none.
    pub session_dir: Option<PathBuf>,
    /// Where the projects opened are listed, the last first, for
    /// `(recent-projects)`. `None` to list none.
    pub projects_file: Option<PathBuf>,
    /// Where the files `load` takes from GitHub are kept: `github.rs`.
    /// `None` to take none.
    pub github_dir: Option<PathBuf>,
    /// Where plugins from repositories are kept: `plugins/store.rs`.
    /// `None` to keep none.
    pub plugins_dir: Option<PathBuf>,
    /// Where `med:` plugins are taken from as they are, not installed:
    /// `$MED_EXAMPLES_DIR`, or the `med-examples-dir` option.
    pub examples_dir: Option<PathBuf>,
}

impl Settings {
    pub const FONT_SIZE: f32 = 14.;
    pub const KEY_TIMEOUT: Duration = Duration::from_millis(1000);
    pub const SCROLL_OFF: usize = 3;
    pub const TEXT_WIDTH: usize = 80;
    pub const RECOVERY_DELAY: Duration = Duration::from_millis(1000);
    pub const RECOVERY_MAX_SIZE: usize = 32 << 20;
    pub const LINE_HEIGHT: f32 = 1.5;
    pub const TERMINAL_LINE_HEIGHT: f32 = 1.4;

    /// The font the editor's text is drawn in; `mono`, the theme's
    /// monospace family, where no family is set.
    pub fn editor_font(&self, mono: &SharedString) -> Font {
        self.editor_font_with(mono, self.ligatures)
    }

    /// The editor's font with ligatures on or off whatever `ligatures`
    /// says: a tab's own, from `set-buffer-option`.
    pub fn editor_font_with(&self, mono: &SharedString, ligatures: bool) -> Font {
        self.font(self.font_family.as_ref().unwrap_or(mono), ligatures)
    }

    /// The font of the terminal: its own family, else the editor's.
    pub fn terminal_font(&self, mono: &SharedString) -> Font {
        let family = self
            .terminal_font_family
            .as_ref()
            .or(self.font_family.as_ref());
        self.font(family.unwrap_or(mono), self.ligatures)
    }

    pub fn terminal_font_size(&self) -> f32 {
        self.terminal_font_size.unwrap_or(self.font_size)
    }

    fn font(&self, family: &SharedString, ligatures: bool) -> Font {
        let mut features = self.font_features.clone();
        if !ligatures {
            features.retain(|(tag, _)| tag != "calt" && tag != "liga");
            features.extend([("calt".into(), 0), ("liga".into(), 0)]);
        }
        let fallbacks = self.font_fallbacks.iter().map(|f| f.to_string()).collect();
        Font {
            family: family.clone(),
            features: FontFeatures(std::sync::Arc::new(features)),
            fallbacks: (!self.font_fallbacks.is_empty())
                .then(|| FontFallbacks::from_fonts(fallbacks)),
            weight: self.font_weight,
            style: FontStyle::Normal,
        }
    }
}

impl Global for Settings {}

/// The editor's font, for the fixed-width text outside it: popups, panels
/// and the status bar.
pub fn mono_font(cx: &App) -> Font {
    cx.global::<Settings>()
        .editor_font(&cx.theme().mono_font_family)
}

/// Vim state shared by every editor: registers, last search, last change.
pub struct VimGlobal(pub med_vim::Shared);

impl Global for VimGlobal {}

/// The directory med was started from. An AppImage's launcher changes into
/// the image's own `usr/` before running med, leaving the real one in
/// `$OWD`; go back there so relative arguments, and anything med runs,
/// see the directory the user did.
fn launch_dir() -> PathBuf {
    let var = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    if var("APPIMAGE").is_some()
        && let Some(owd) = var("OWD")
        && std::env::set_current_dir(&owd).is_ok()
    {
        return PathBuf::from(owd);
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"))
}

/// `--config-dir` and `--state-dir`, set once before GPUI starts.
static CONFIG_DIR: OnceLock<PathBuf> = OnceLock::new();
static STATE_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Where the user's files are: `--config-dir`, `$MED_CONFIG_DIR`,
/// `$XDG_CONFIG_HOME/med` or `~/.config/med`.
pub fn config_dir() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    if let Some(dir) = CONFIG_DIR.get() {
        Some(dir.clone())
    } else if let Some(dir) = var("MED_CONFIG_DIR") {
        Some(PathBuf::from(dir))
    } else if let Some(dir) = var("XDG_CONFIG_HOME") {
        Some(PathBuf::from(dir).join("med"))
    } else {
        Some(PathBuf::from(var("HOME")?).join(".config").join("med"))
    }
}

/// Where med keeps what it remembers between runs: `--state-dir`,
/// `$MED_STATE_DIR`, `$XDG_STATE_HOME/med` or `~/.local/state/med`.
pub fn state_dir() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    if let Some(dir) = STATE_DIR.get() {
        Some(dir.clone())
    } else if let Some(dir) = var("MED_STATE_DIR") {
        Some(PathBuf::from(dir))
    } else if let Some(dir) = var("XDG_STATE_HOME") {
        Some(PathBuf::from(dir).join("med"))
    } else {
        Some(
            PathBuf::from(var("HOME")?)
                .join(".local")
                .join("state")
                .join("med"),
        )
    }
}

/// The globals views read: vim state, commands, key tables, panels, the
/// script interpreter. Needs no window system, so headless code can
/// stop here.
pub fn init_globals(cx: &mut App) {
    let mut vim = med_vim::Shared::default();
    vim.auto_pairs = true;
    cx.set_global(VimGlobal(vim));
    commands::init(cx);
    defaults::init(cx);
    panel::init(cx);
    user_panel::init(cx);
    script::init(cx);
}

/// Globals and key bindings; everything a window needs before it opens.
pub fn init(cx: &mut App) {
    gpui::init(cx);
    // The window's root moves focus on `tab`, before any view hears of it:
    // here `tab` is a key for the editor, panels and terminal to have.
    cx.bind_keys([
        KeyBinding::new("tab", NoAction, Some("Root")),
        KeyBinding::new("shift-tab", NoAction, Some("Root")),
    ]);
    // gpui-component starts out light; follow the system instead.
    theme::apply(None, cx);
    cx.set_global(Settings {
        font_family: std::env::var("MED_FONT").ok().map(SharedString::from),
        font_size: std::env::var("MED_FONT_SIZE")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(Settings::FONT_SIZE),
        ui_font_size: None,
        line_height: Settings::LINE_HEIGHT,
        font_weight: FontWeight::NORMAL,
        font_features: Vec::new(),
        ligatures: true,
        font_fallbacks: Vec::new(),
        terminal_font_family: None,
        terminal_font_size: None,
        terminal_line_height: Settings::TERMINAL_LINE_HEIGHT,
        terminal_split: Some(pane::Axis::Column),
        lsp: std::env::var_os("MED_NO_LSP").is_none(),
        key_timeout: Some(Settings::KEY_TIMEOUT),
        format_on_save: false,
        code_actions_on_save: Vec::new(),
        tab_width: None,
        relative_number: false,
        scroll_off: Settings::SCROLL_OFF,
        text_width: Settings::TEXT_WIDTH,
        cursor_line: true,
        color_columns: Vec::new(),
        wrap: false,
        inlay_hints: false,
        code_lens: false,
        semantic_tokens: true,
        document_colors: true,
        linked_editing: false,
        format_on_type: false,
        indent_guides: false,
        whitespace: false,
        sticky_scroll: false,
        injections: true,
        // Turned on by `run`: tests must not start git for every file.
        git_gutter: false,
        theme: theme::ThemeChoice::System,
        undo_file: false,
        // Turned on by `run`: tests must not start the user's shell.
        project_env: false,
        // Turned on by `run` too: tests must not write to $HOME.
        session_dir: None,
        projects_file: None,
        undo_dir: None,
        recovery: true,
        recovery_delay: Settings::RECOVERY_DELAY,
        recovery_max_size: Settings::RECOVERY_MAX_SIZE,
        recovery_dir: None,
        github_dir: None,
        plugins_dir: None,
        examples_dir: None,
    });
    init_globals(cx);
    // With no window to ask about unsaved work, quitting just quits.
    cx.on_action(|action: &RunCommand, cx| {
        if action.0 == "workspace.quit_all" {
            cx.quit();
        }
    });
}

/// Run the editor: parse the command line, open the window, block until quit.
pub fn run() {
    // Answered before GPUI starts, so `--help`, `--version` and a mistake
    // need no window or display.
    let mut args = cli::parse(std::env::args_os()).unwrap_or_else(|error| error.exit());
    let cwd = launch_dir();
    if let Some(dir) = &args.config_dir {
        CONFIG_DIR.set(cli::absolute(dir, &cwd)).ok();
    }
    if let Some(dir) = &args.state_dir {
        STATE_DIR.set(cli::absolute(dir, &cwd)).ok();
    }
    if let Some(command) = args.command.take() {
        std::process::exit(subcommands::run(command, args, cwd));
    }
    let socket = state_dir().map(|dir| instance::socket_in(&dir));
    if args.serve {
        // Started by a med leaving the terminal, to be the one that stays.
        let listener = match socket.map(|socket| instance::connect(&socket, None)) {
            Some(instance::Found::Listen(listener)) => listener,
            // Another, started at the same time, listens: it is sent to.
            Some(instance::Found::Sent(_)) => std::process::exit(0),
            Some(instance::Found::Alone(why)) => fail(&why),
            None => fail("No state directory to listen in: set MED_STATE_DIR"),
        };
        return open_app(args, None, Some(listener));
    }
    // Leaving the terminal, unless asked not to. A med with no terminal,
    // as one Finder started, has none to leave, and is the one to stay;
    // but `-w` waits through the socket, as a git with no terminal asks.
    let leave = !args.foreground() && (in_terminal() || args.wait);
    let mut start = args.project(&cwd);
    // Read to the end before anything else: a med started to stay is
    // given it, with no stdin of its own.
    if args.reads_stdin() {
        start.stdin = Some(read_stdin().unwrap_or_else(|why| fail(&why)));
    }
    let stdin = start.stdin.clone();
    let socket = match socket {
        Some(socket) if !args.new_instance() => socket,
        // A med of its own, which `-w` waits on until it quits.
        _ if leave && !args.wait => std::process::exit(leave_terminal(&cwd, stdin.as_deref())),
        _ => return open_app(args, Some(start), None),
    };
    let request = instance::Request::new(start.clone(), args.wait);
    if leave {
        // Before a med is started to be sent it.
        if let Err(why) = request.line() {
            fail(&why);
        }
        match send_or_start(&socket, &request, &cwd) {
            Ok(code) => std::process::exit(code),
            Err(why) => {
                eprintln!("med: other meds cannot send files here: {why}");
                if !args.wait {
                    std::process::exit(leave_terminal(&cwd, stdin.as_deref()));
                }
                return open_app(args, Some(start), None);
            }
        }
    }
    // Staying in the terminal: with a med running, it opens the files, and
    // this one is done; with none, this one opens them, and listens.
    let listener = match instance::connect(&socket, Some(&request)) {
        instance::Found::Sent(result) => std::process::exit(exit_code(result)),
        instance::Found::Listen(listener) => Some(listener),
        instance::Found::Alone(why) => {
            eprintln!("med: other meds cannot send files here: {why}");
            None
        }
    };
    open_app(args, Some(start), listener);
}

/// Say what went wrong, and exit with 1.
fn fail(why: &str) -> ! {
    eprintln!("med: {why}");
    std::process::exit(1);
}

fn exit_code(result: Result<(), String>) -> i32 {
    match result {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("med: {error}");
            1
        }
    }
}

/// What `med -` edits: stdin, to its end, as text.
fn read_stdin() -> Result<String, String> {
    use std::io::{IsTerminal as _, Read as _};
    let mut stdin = std::io::stdin();
    if stdin.is_terminal() {
        eprintln!("med: reading from stdin (ctrl-d to end)");
    }
    let mut bytes = Vec::new();
    stdin
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Cannot read stdin: {error}"))?;
    String::from_utf8(bytes).map_err(|_| "What was read from stdin is not UTF-8 text".to_string())
}

/// Whether med was started in a terminal, to leave.
fn in_terminal() -> bool {
    use std::io::IsTerminal as _;
    std::io::stdin().is_terminal()
        || std::io::stdout().is_terminal()
        || std::io::stderr().is_terminal()
}

/// How long a med leaving the terminal waits for the one it started to
/// listen: it does before GPUI starts.
const STARTING: std::time::Duration = std::time::Duration::from_secs(10);

/// Send `request` to the med running, or start one to stay when this one
/// leaves the terminal, and send it there. Gives the exit code, or why
/// no med can be sent to.
fn send_or_start(
    socket: &std::path::Path,
    request: &instance::Request,
    cwd: &std::path::Path,
) -> Result<i32, String> {
    let mut started: Option<std::process::Child> = None;
    let deadline = std::time::Instant::now() + STARTING;
    loop {
        match instance::reach(socket, request) {
            instance::Reached::Sent(result) => return Ok(exit_code(result)),
            instance::Reached::Unreachable(why) if started.is_none() => return Err(why),
            instance::Reached::Unreachable(why) => fail(&why),
            instance::Reached::Gone => {}
        }
        match &mut started {
            None => {
                let mut args = vec![std::ffi::OsString::from("--serve")];
                if let Some(dir) = state_dir() {
                    args.extend(["--state-dir".into(), dir.into_os_string()]);
                }
                match start_detached(&args, cwd, None) {
                    Ok(child) => started = Some(child),
                    Err(error) => fail(&format!("Cannot start med: {error}")),
                }
            }
            Some(child) => {
                // Gone at once, with nothing listening: started to fail. One
                // that found another listening exits with 0.
                if let Ok(Some(status)) = child.try_wait()
                    && !status.success()
                {
                    fail(&format!(
                        "med stopped as it started ({status}){}",
                        see_log()
                    ));
                }
                if std::time::Instant::now() > deadline {
                    fail(&format!(
                        "med did not start in {} s{}",
                        STARTING.as_secs(),
                        see_log()
                    ));
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
    }
}

/// Start a med of its own that stays when this one leaves the terminal,
/// given the same arguments, and what `-` read: what it prints goes to
/// the log. Gives the exit code.
fn leave_terminal(cwd: &std::path::Path, stdin: Option<&str>) -> i32 {
    let args = std::iter::once(std::ffi::OsString::from("--foreground"))
        .chain(std::env::args_os().skip(1))
        .collect::<Vec<_>>();
    match start_detached(&args, cwd, stdin) {
        Ok(_) => 0,
        Err(error) => {
            eprintln!("med: Cannot start med: {error}");
            1
        }
    }
}

/// Start this med again with `args`, in `cwd`, on its own: in a session of
/// its own, which closing the terminal does not end, printing to the log.
/// Its stdin is `stdin`, or nothing.
fn start_detached(
    args: &[std::ffi::OsString],
    cwd: &std::path::Path,
    stdin: Option<&str>,
) -> std::io::Result<std::process::Child> {
    use std::os::unix::process::CommandExt as _;
    use std::process::Stdio;
    // An AppImage's files are there only while it runs: it is started
    // again, not what it holds.
    let program = cli_install::program()
        .ok_or_else(|| std::io::Error::other("cannot tell where this med is"))?;
    let mut command = std::process::Command::new(program);
    command.args(args).current_dir(cwd).stdin(match stdin {
        Some(_) => Stdio::piped(),
        None => Stdio::null(),
    });
    match log_file() {
        Some(log) => command.stdout(log.try_clone()?).stderr(log),
        None => command.stdout(Stdio::null()).stderr(Stdio::null()),
    };
    // SAFETY: only setsid, which is async-signal-safe, between fork and
    // exec.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = command.spawn()?;
    // Read by it to the end before it starts GPUI; closed then, for it
    // to see the end.
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        use std::io::Write as _;
        pipe.write_all(text.as_bytes())?;
    }
    Ok(child)
}

/// The longest the log grows to before it starts again.
const LOG_MOST: u64 = 1 << 20;

/// Where a med that left the terminal prints what goes wrong.
fn log_path() -> Option<PathBuf> {
    state_dir().map(|dir| dir.join("med.log"))
}

fn log_file() -> Option<std::fs::File> {
    let path = log_path()?;
    std::fs::create_dir_all(path.parent()?).ok()?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .ok()?;
    if file.metadata().is_ok_and(|meta| meta.len() > LOG_MOST) {
        file.set_len(0).ok();
    }
    Some(file)
}

fn see_log() -> String {
    log_path()
        .map(|path| format!(": see {}", path.display()))
        .unwrap_or_default()
}

/// Start GPUI and open `start`'s window, or with none, wait to be sent
/// one; with `listener`, take what other meds send. Blocks until quit.
fn open_app(args: cli::Cli, start: Option<cli::Start>, listener: Option<instance::Listener>) {
    // A panic of the last med, if none has said it yet; and this one's,
    // kept from now on.
    let crash_dir = state_dir().map(|dir| dir.join("crash"));
    let crashed = crash_dir.as_deref().and_then(crash::unsaid);
    if let Some(dir) = crash_dir {
        crash::install(dir);
    }
    gpui::application()
        .with_assets(gpui::assets::Assets)
        // What a Markdown preview's images on the web are fetched with.
        .with_http_client(std::sync::Arc::new(curl_http::CurlHttpClient))
        .run(move |cx| {
            init(cx);
            configure(&args, cx);
            cx.set_global(crash::Unsaid(crashed));
            // The theme files, for the init file to name, and then watched:
            // a theme changed there is changed here.
            if let Some(themes) = load_themes(cx) {
                // The watcher reads the files again into the registry, and
                // says nothing more: the theme is put on again from there.
                // Putting it on never changes the registry.
                let dir = themes.clone();
                cx.observe_global::<gpui::component::ThemeRegistry>(move |cx| {
                    theme::reload_med_colors(&dir, cx);
                    theme::apply(None, cx);
                })
                .detach();
                gpui::component::ThemeRegistry::watch_dir(themes, cx, |_| {}).ok();
            }
            // Not in `init`: tests must not depend on what is in $HOME.
            script::load_init(cx);
            // There is nothing to do with no window: the last one closed,
            // med quits.
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            match start {
                Some(start) => {
                    cx.activate(true);
                    let (window, workspace) = open_start(&start, cx);
                    workspace::update(
                        &window,
                        &workspace.downgrade(),
                        cx,
                        |workspace, window, cx| {
                            if let Some(text) = &start.stdin {
                                workspace.open_text(text, window, cx);
                            }
                            workspace.start(&start.files, start.commands.clone(), window, cx)
                        },
                    );
                }
                // Started to be sent what to open: if nothing is, it quits.
                None => {
                    cx.spawn(async |cx| {
                        cx.background_executor().timer(STARTING * 3).await;
                        cx.update(|cx| {
                            if cx.windows().is_empty() {
                                cx.quit();
                            }
                        });
                    })
                    .detach();
                }
            }
            // Not before: what other meds send waits for the init file.
            if let Some(listener) = listener {
                instance::serve(listener, open_sent, cx);
            }
        });
}

/// Open what another `med` sent, as `open_request` does. A med left with
/// no window by it, as one started only to listen is when the files
/// could not be opened, quits.
fn open_sent(
    start: cli::Start,
    wait: bool,
    cx: &mut App,
) -> Result<Option<instance::Closed>, String> {
    let opened = open_request(start, wait, cx);
    if cx.windows().is_empty() {
        cx.quit();
    }
    opened
}

/// Open what a `med` started later sent: in the window of its project,
/// or of a project its files are all in, or else a new one; then put the
/// cursor where it said and run its commands, and bring the window up.
/// With `wait`, gives what is answered once the files it named are
/// closed, or with none, the window.
pub fn open_request(
    start: cli::Start,
    wait: bool,
    cx: &mut App,
) -> Result<Option<instance::Closed>, String> {
    let open = workspace::all(cx);
    let root_of = |workspace: &WeakEntity<Workspace>, cx: &App| {
        workspace
            .read_with(cx, |workspace, _| workspace.root().to_path_buf())
            .ok()
    };
    let found = open
        .iter()
        .find(|(_, workspace)| root_of(workspace, cx).as_ref() == Some(&start.root))
        .or_else(|| {
            if start.files.is_empty() {
                return None;
            }
            // The innermost, of a project inside another.
            open.iter()
                .filter_map(|open| Some((open, root_of(&open.1, cx)?)))
                .filter(|(_, root)| start.files.iter().all(|file| file.path.starts_with(root)))
                .max_by_key(|(_, root)| root.components().count())
                .map(|(open, _)| open)
        })
        .cloned();
    let (window, workspace) = match found {
        Some((window, workspace)) => {
            workspace::update(&window, &workspace, cx, |workspace, window, cx| {
                for file in &start.files {
                    workspace.open_path(&file.path, window, cx);
                }
                // The first named is the one shown, as in a new window.
                if let Some(first) = start.files.first() {
                    workspace.open_path(&first.path, window, cx);
                }
            });
            (window, workspace)
        }
        None => {
            let (window, workspace) = open_start(&start, cx);
            (window, workspace.downgrade())
        }
    };
    // Up first: a command may close it, or quit med.
    cx.activate(true);
    let text = workspace::update(&window, &workspace, cx, |workspace, window, cx| {
        window.activate_window();
        // Shown, after the files: it is what was just given.
        let text = start
            .stdin
            .as_ref()
            .map(|text| workspace.open_text(text, window, cx).downgrade());
        workspace.start(&start.files, start.commands.clone(), window, cx);
        text
    })
    .ok_or_else(|| "The window closed".to_string())?;
    if !wait {
        return Ok(None);
    }
    // As the workspace has them, for a file that is not there yet too.
    let paths = start
        .files
        .iter()
        .map(|file| {
            file.path
                .canonicalize()
                .unwrap_or_else(|_| file.path.clone())
        })
        .collect();
    Ok(Some(match workspace.upgrade() {
        Some(workspace) => waiting::until_closed(window, &workspace, paths, text, cx),
        // Its commands closed the window: closed already.
        None => {
            let (done, closed) = futures::channel::oneshot::channel();
            done.send(()).ok();
            closed
        }
    }))
}

/// Read the theme files of the configuration directory, for the init
/// file to name: one it names that is not there stops it. Gives the
/// directory they are in; one that is not there is not made.
fn load_themes(cx: &mut App) -> Option<PathBuf> {
    let themes = config_dir()?.join("themes");
    themes.is_dir().then(|| {
        theme::load_dir(&themes, cx);
        themes
    })
}

/// What `run` turns on and tests must not: git, the project's
/// environment, and the directories med keeps things in; as `args` and
/// the environment say.
fn configure(args: &cli::Cli, cx: &mut App) {
    let settings = cx.global_mut::<Settings>();
    if args.no_lsp {
        settings.lsp = false;
    }
    settings.project_env = !args.no_project_env && std::env::var_os("MED_NO_PROJECT_ENV").is_none();
    settings.git_gutter = true;
    settings.session_dir = (!args.no_session && std::env::var_os("MED_NO_SESSION").is_none())
        .then(state_dir)
        .flatten()
        .map(|dir| dir.join("sessions"));
    settings.undo_dir = state_dir().map(|dir| dir.join("undo"));
    settings.recovery_dir = std::env::var_os("MED_NO_RECOVERY")
        .is_none()
        .then(state_dir)
        .flatten()
        .map(|dir| dir.join("recovery"));
    if let Some(dir) = &settings.recovery_dir
        && let Err(error) = recovery::hold_lock(dir)
    {
        // Without its lock, another med would take this one's unsaved
        // changes for left behind.
        eprintln!("med: unsaved changes are not kept: {error}");
        settings.recovery_dir = None;
    }
    settings.projects_file = state_dir().map(|dir| dir.join("projects"));
    settings.github_dir = state_dir().map(|dir| dir.join("github"));
    settings.plugins_dir = state_dir().map(|dir| dir.join("plugins"));
    settings.examples_dir = std::env::var("MED_EXAMPLES_DIR")
        .ok()
        .filter(|dir| !dir.is_empty())
        .map(
            |dir| match (dir.strip_prefix("~/"), std::env::var_os("HOME")) {
                (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
                _ => std::path::absolute(&dir).unwrap_or_else(|_| PathBuf::from(&dir)),
            },
        );
}

/// Open a window on the project at `root`, with `files` open in it, or
/// with its session if there are none.
pub fn open_workspace(
    root: PathBuf,
    files: Vec<PathBuf>,
    cx: &mut App,
) -> (AnyWindowHandle, Entity<Workspace>) {
    let session = files.is_empty();
    open_window(root, files, session, cx)
}

/// A window on the project a command line named, with its files open, or
/// with none (and nothing from stdin), what the project's session had.
fn open_start(start: &cli::Start, cx: &mut App) -> (AnyWindowHandle, Entity<Workspace>) {
    let session = start.files.is_empty() && start.stdin.is_none();
    open_window(start.root.clone(), start.paths(), session, cx)
}

fn open_window(
    root: PathBuf,
    files: Vec<PathBuf>,
    session: bool,
    cx: &mut App,
) -> (AnyWindowHandle, Entity<Workspace>) {
    let bounds = Bounds::centered(None, size(px(1280.), px(820.)), cx);
    gpui::open_window(
        // The title bar is drawn by the workspace, which a program can give
        // a layout of its own (`defpanel :at 'title`).
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("med".into()),
                ..TitleBar::title_bar_options()
            }),
            ..TitleBar::window_options()
        },
        cx,
        |window, cx| cx.new(|cx| Workspace::opening(root, files, session, window, cx)),
    )
    .expect("failed to open window")
}

/// Bring up the window on the project at `root`: the one there is, or a
/// new one. Done once whatever is being done now is done, as it looks at
/// every workspace.
pub fn open_project(root: PathBuf, cx: &mut App) {
    cx.defer(move |cx| {
        let open = workspace::all(cx).into_iter().find(|(_, workspace)| {
            let read = |workspace: &Workspace, _: &App| workspace.root() == root;
            workspace.read_with(cx, read).unwrap_or(false)
        });
        match open {
            Some((window, _)) => {
                window
                    .update(cx, |_, window, _| window.activate_window())
                    .ok();
            }
            None => {
                open_workspace(root, Vec::new(), cx);
            }
        }
    });
}
