//! Headless end-to-end tests: a real `Workspace` in a test window, driven by
//! simulated keystrokes. The panels are the ones in `examples/`, loaded as
//! an init file would load them.

use crate::keymap::PanelKeymaps;
use crate::user_panel::UserPanels;
use crate::workspace::Workspace;
use gpui::{Entity, FontWeight, Modifiers, TestAppContext, VisualTestContext, point, px};
use med_vim::{MapMode, Mode};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// A scratch project directory, removed on drop.
struct Project(PathBuf);

impl Project {
    fn new(files: &[(&str, &str)]) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "med-ui-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        for (name, text) in files {
            let path = dir.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        Self(dir)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.path(name)).unwrap()
    }

    fn git(&self, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(&self.0)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn git_init(&self) {
        self.git(&["init", "-q", "-b", "main"]);
        self.git(&["config", "user.name", "Test"]);
        self.git(&["config", "user.email", "test@example.invalid"]);
        self.git(&["config", "commit.gpgsign", "false"]);
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `examples/`, to install the default configuration from with no network.
fn examples() -> crate::defaults::Source {
    crate::defaults::Source::Dir(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples"))
}

const VIM: &str = include_str!("../../../examples/vim.mlisp");
const KEYS: &str = include_str!("../../../examples/keys.mlisp");
const TREE: &str = include_str!("../../../examples/tree.mlisp");
const PICKER: &str = include_str!("../../../examples/picker.mlisp");
const GIT: &str = include_str!("../../../examples/git.mlisp");
/// The git tab without the pane at its right, for what is not about it.
const NO_SIDE: &str = "(set! git-side false)";
/// Diffs as git writes them, not side by side, however wide the tab.
const UNIFIED: &str = "(set! git-split-width 10000)";
const WHICH_KEY: &str = include_str!("../../../examples/which-key.mlisp");
const TODO: &str = include_str!("../../../examples/todo.mlisp");
const DIRED: &str = include_str!("../../../examples/dired.mlisp");
const OIL: &str = include_str!("../../../examples/oil.mlisp");
const STATUSLINE: &str = include_str!("../../../examples/statusline.mlisp");
const TITLEBAR: &str = include_str!("../../../examples/titlebar.mlisp");
const RSS: &str = include_str!("../../../examples/rss.mlisp");
const IMAGES: &str = include_str!("../../../examples/images.mlisp");
const STRUCTURAL: &str = include_str!("../../../examples/structural.mlisp");
const AUTO_SAVE: &str = include_str!("../../../examples/auto-save.mlisp");
const MAKE: &str = include_str!("../../../examples/make.mlisp");

/// How tall the title bar is, which the window's other bars and panels are
/// below.
const TITLE: f32 = 34.; // gpui::component::TITLE_BAR_HEIGHT

fn open<'a>(
    project: &Project,
    files: &[&str],
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    open_with(&[], project, files, cx)
}

/// An example's program without its `module` form, line for line: run in
/// `user`, as a program in the init file is, so that a test can look at
/// what it keeps by the names it has there. Each is loaded as a plugin,
/// in its module, by `the_examples_load_together`.
fn program(source: &str) -> String {
    let Some(start) = source.find("\n(module ").map(|at| at + 1) else {
        return source.to_string();
    };
    let mut depth = 0;
    let mut in_text = false;
    let mut end = start;
    for (at, char) in source[start..].char_indices() {
        match char {
            '"' => in_text = !in_text,
            '(' if !in_text => depth += 1,
            ')' if !in_text => {
                depth -= 1;
                if depth == 0 {
                    end = start + at + 1;
                    break;
                }
            }
            _ => {}
        }
    }
    let lines = "\n".repeat(source[start..end].matches('\n').count());
    format!("{}{lines}{}", &source[..start], &source[end..])
}

/// `examples/`, for `med:` plugins to be taken from as they are.
fn examples_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

/// The keys of `examples/`, which every test types: med binds none.
fn bind_example_keys(cx: &mut gpui::App) {
    for program in [VIM, KEYS].map(program) {
        if let Err(error) = crate::script::eval(&program, cx) {
            panic!("{error}");
        }
    }
}

/// Open a window after the example keys and `programs` have run, as an
/// init file would have.
fn open_with<'a>(
    programs: &[&str],
    project: &Project,
    files: &[&str],
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    open_window(true, programs, project, files, cx)
}

fn open_window<'a>(
    keys: bool,
    programs: &[&str],
    project: &Project,
    files: &[&str],
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    cx.update(|cx| {
        crate::init(cx);
        // Language servers wake tasks from their own threads, which the
        // deterministic test executor rejects; tests/lsp.rs covers them.
        cx.global_mut::<crate::Settings>().lsp = false;
        if keys {
            bind_example_keys(cx);
        }
        for program in programs.iter().map(|source| program(source)) {
            if let Err(error) = crate::script::eval(&program, cx) {
                panic!("{error}");
            }
        }
    });
    let root = project.0.clone();
    let files: Vec<PathBuf> = files.iter().map(|f| project.path(f)).collect();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, files, window, cx));
    cx.run_until_parked();
    (workspace, cx)
}

fn text(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    workspace.read_with(cx, |ws, cx| ws.active_editor().unwrap().read(cx).buf.text())
}

fn mode(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Mode {
    workspace.read_with(cx, |ws, cx| ws.active_editor().unwrap().read(cx).vim.mode)
}

/// (line, column), 1-based.
fn cursor(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> (usize, usize) {
    workspace.read_with(cx, |ws, cx| {
        ws.active_editor().unwrap().read(cx).cursor_position()
    })
}

fn active_file(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<PathBuf> {
    workspace.read_with(cx, |ws, cx| {
        ws.active_editor().and_then(|e| e.read(cx).path.clone())
    })
}

/// What a form comes to, as text: for looking at what a program keeps.
fn lisp(source: &str, cx: &mut VisualTestContext) -> String {
    match cx.update(|_, cx| crate::script::eval(source, cx)) {
        Ok(value) => value.to_string(),
        Err(error) => panic!("{source}: {error}"),
    }
}

fn shown_panel(panel: &str, cx: &mut VisualTestContext) -> bool {
    shown(panel, cx)
}

fn shown(panel: &str, cx: &mut VisualTestContext) -> bool {
    let ws = workspace_id(cx);
    cx.update(|_, cx| cx.global::<UserPanels>().is_shown(panel, ws))
}

/// The workspace in the window `cx` is of, by its id.
fn workspace_id(cx: &mut VisualTestContext) -> Option<gpui::EntityId> {
    cx.update(|window, cx| {
        let here = window.window_handle();
        let all = crate::workspace::all(cx);
        let found = all.into_iter().find(|(window, _)| *window == here);
        found.map(|(_, workspace)| workspace.entity_id())
    })
}

/// Wait on real time for something that happens off the test executor
/// (git subprocesses are synchronous, language servers are not).
fn wait_for(
    cx: &mut VisualTestContext,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) -> bool {
    cx.executor().allow_parking();
    for _ in 0..400 {
        cx.run_until_parked();
        if done(cx) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    false
}

#[gpui::test]
fn edits_with_vim_keys_and_saves(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.rs", "fn main() {\n    one();\n    two();\n}\n")]);
    let (ws, cx) = open(&project, &["a.rs"], cx);
    assert_eq!(mode(&ws, cx), Mode::Normal);

    // Normal-mode commands.
    cx.simulate_keystrokes("j d d");
    assert_eq!(text(&ws, cx), "fn main() {\n    two();\n}\n");
    assert_eq!(cursor(&ws, cx), (2, 5));

    // Insert mode: text arrives through the input handler, like real typing.
    cx.simulate_keystrokes("shift-o t h r e e ( ) ; escape");
    assert_eq!(mode(&ws, cx), Mode::Normal);
    assert_eq!(text(&ws, cx), "fn main() {\n    three();\n    two();\n}\n");

    // Undo, redo, dot-repeat, counts.
    cx.simulate_keystrokes("u");
    assert_eq!(text(&ws, cx), "fn main() {\n    two();\n}\n");
    cx.simulate_keystrokes("ctrl-r");
    assert_eq!(text(&ws, cx), "fn main() {\n    three();\n    two();\n}\n");
    cx.simulate_keystrokes("g g c w p u b space f n escape");
    assert_eq!(
        text(&ws, cx),
        "pub fn main() {\n    three();\n    two();\n}\n"
    );

    // Visual mode + operator.
    cx.simulate_keystrokes("j shift-v j d");
    assert_eq!(text(&ws, cx), "pub fn main() {\n}\n");

    // Ex command line: also typed through the input handler.
    assert!(ws.read_with(cx, |ws, cx| ws.active_editor().unwrap().read(cx).is_dirty()));
    cx.simulate_keystrokes(": w enter");
    assert_eq!(project.read("a.rs"), "pub fn main() {\n}\n");
    assert!(!ws.read_with(cx, |ws, cx| ws.active_editor().unwrap().read(cx).is_dirty()));

    // Search and substitute.
    cx.simulate_keystrokes("/ m a i n enter");
    assert_eq!(cursor(&ws, cx), (1, 8));
    cx.simulate_keystrokes(": % s / m a i n / r u n / enter");
    assert_eq!(text(&ws, cx), "pub fn run() {\n}\n");
}

#[gpui::test]
fn refuses_to_drop_unsaved_changes(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n"), ("b.txt", "two\n")]);
    let (ws, cx) = open(&project, &["a.txt", "b.txt"], cx);
    assert_eq!(ws.read_with(cx, |ws, _| ws.tabs().len()), 2);

    // gt / gT switch tabs.
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));
    cx.simulate_keystrokes("g t");
    assert_eq!(active_file(&ws, cx), Some(project.path("b.txt")));
    cx.simulate_keystrokes("g shift-t");
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));

    cx.simulate_keystrokes("x : q enter");
    assert_eq!(
        ws.read_with(cx, |ws, _| ws.tabs().len()),
        2,
        ":q must not close a dirty tab"
    );
    cx.simulate_keystrokes(": q ! enter");
    assert_eq!(ws.read_with(cx, |ws, _| ws.tabs().len()), 1);
    assert_eq!(project.read("a.txt"), "one\n");

    // :e opens (or creates) a file relative to the project root.
    cx.simulate_keystrokes(": e space n e w . t x t enter");
    assert_eq!(active_file(&ws, cx), Some(project.path("new.txt")));
    cx.simulate_keystrokes("i h i escape : w enter");
    assert_eq!(project.read("new.txt"), "hi\n");
}

#[gpui::test]
fn programs_search_and_replace_code_by_its_shape(cx: &mut TestAppContext) {
    let b = "fn b() {
    say(\"字😀\"); let x = two(1,
        2).unwrap();
    five() /* c */ .unwrap();
    four(1).unwrap();
}
";
    let project = Project::new(&[
        ("src/a.rs", "fn a() {\n    one().unwrap();\n}\n"),
        ("src/b.rs", b),
        ("notes.md", "one().unwrap()\n"),
    ]);
    let (ws, cx) = open(&project, &["src/a.rs"], cx);
    // What is in the tab, not yet written, is what is searched.
    cx.simulate_keystrokes("j I");
    cx.simulate_input("say(\"字😀\"); ");
    cx.simulate_keystrokes("escape A");
    cx.simulate_input(" // 字 three().unwrap()");
    cx.simulate_keystrokes("escape");
    let a = "fn a() {\n    say(\"字😀\"); one().unwrap(); // 字 three().unwrap()\n}\n";
    assert_eq!(text(&ws, cx), a);

    // Given a replacement, each place says what it would be made; nil
    // for the one with a comment the replacement would lose.
    lisp("(def found 'waiting)", cx);
    eval_in(
        &ws,
        r#"(structural-search "$x$.unwrap()" nil 100 "$x$?" (fn (places) (set! found places)))"#,
        cx,
    );
    // It waits a moment for more to be typed, as `grep` does.
    cx.executor().advance_clock(Duration::from_millis(500));
    assert!(wait_for(cx, |cx| lisp("found", cx) != "waiting"));
    assert_eq!(
        lisp(
            "(map (fn (p) (list (get p :file) (get p :line) (get p :col) (get p :end-line) (get p :end-col) (get p :replacement))) found)",
            cx
        ),
        r#"(("src/a.rs" 2 16 2 30 "one()?") ("src/b.rs" 2 24 3 20 "two(1,\n        2)?") ("src/b.rs" 4 5 4 29 nil) ("src/b.rs" 5 5 5 21 "four(1)?"))"#
    );
    assert_eq!(lisp("(get (first found) :captures)", cx), r#"(:x "one()")"#);
    assert_eq!(
        lisp("(get (first found) :text)", cx),
        r#""say(\"字😀\"); one().unwrap(); // 字 three().unwrap()""#
    );

    // A pattern that is no Rust, a language there is none of, and a
    // replacement with a name the pattern has not.
    for wrong in [
        r#"(structural-search "fn (((" "rust" 10 (fn (p) p))"#,
        r#"(structural-search "$x$" "cobol" 10 (fn (p) p))"#,
        r#"(structural-replace "$x$.unwrap()" "$y$?" 'rust (fn (d) d))"#,
    ] {
        let result = cx.update(|_, cx| crate::script::eval(wrong, cx));
        assert!(result.is_err(), "{wrong}");
    }

    // Only the places chosen: not the one on line 5, and the one that
    // would lose its comment is left.
    lisp("(def done 'waiting)", cx);
    eval_in(
        &ws,
        r#"(structural-replace "$x$.unwrap()" "$x$?" "rust" (filter (fn (p) (not (= (get p :line) 5))) found) (fn (d) (set! done d)))"#,
        cx,
    );
    assert!(wait_for(cx, |cx| lisp("done", cx) != "waiting"));
    assert_eq!(lisp("done", cx), "(:changes 2 :files 2 :skipped 1)");
    // The open file is changed in its tab, the other on disk.
    assert_eq!(text(&ws, cx), a.replace("one().unwrap()", "one()?"));
    assert_eq!(
        project.read("src/a.rs"),
        "fn a() {\n    one().unwrap();\n}\n"
    );
    assert_eq!(project.read("src/b.rs"), b.replace("2).unwrap()", "2)?"));
    assert_eq!(project.read("notes.md"), "one().unwrap()\n");
}

#[gpui::test]
fn the_structural_popup_finds_and_replaces(cx: &mut TestAppContext) {
    let project = Project::new(&[
        (
            "src/a.rs",
            "fn a() {\n    one().unwrap();\n    two().unwrap();\n    three(1).unwrap();\n}\n",
        ),
        ("src/b.rs", "fn b() {\n    four().unwrap();\n}\n"),
    ]);
    let (ws, cx) = open_with(&[STRUCTURAL], &project, &["src/a.rs"], cx);
    let settle = |cx: &mut VisualTestContext| {
        // A search waits a moment for more to be typed.
        cx.executor().advance_clock(Duration::from_millis(500));
        cx.run_until_parked();
    };

    cx.simulate_keystrokes("space shift-r");
    cx.run_until_parked();
    assert!(shown("structural", cx));
    assert_eq!(lisp("structural-language", cx), "\"rust\"");

    // A pattern not yet whole says what is wrong, and finds nothing.
    cx.simulate_input("$x$.unwrap(");
    settle(cx);
    assert_ne!(lisp("structural-problem", cx), "nil");
    assert_eq!(lisp("structural-items", cx), "nil");
    cx.simulate_input(")");
    settle(cx);
    assert_eq!(lisp("structural-problem", cx), "nil");
    assert_eq!(
        lisp("(map (fn (p) (get p :match)) structural-items)", cx),
        r#"("one().unwrap()" "two().unwrap()" "three(1).unwrap()" "four().unwrap()")"#
    );

    // Tab goes to the replacement; each match shows what it would be,
    // once it has been looked for with it.
    cx.simulate_keystrokes("tab");
    cx.simulate_input("$x$?");
    assert_eq!(lisp("structural-found-with", cx), "\"\"");
    settle(cx);
    assert_eq!(lisp("structural-found-with", cx), "\"$x$?\"");
    assert_eq!(lisp("structural-field", cx), "replace");
    assert_eq!(lisp("structural-pattern", cx), "\"$x$.unwrap()\"");
    assert_eq!(
        lisp("(map (fn (p) (get p :replacement)) structural-items)", cx),
        r#"("one()?" "two()?" "three(1)?" "four()?")"#
    );

    // Uncheck the second, and replace the rest.
    cx.simulate_keystrokes("ctrl-n ctrl-t");
    assert_eq!(lisp("structural-off", cx), "(1)");
    cx.simulate_keystrokes("ctrl-r");
    cx.run_until_parked();
    assert_eq!(message(&ws, cx), "Replaced 3 in 2 file(s)");
    assert_eq!(
        text(&ws, cx),
        "fn a() {\n    one()?;\n    two().unwrap();\n    three(1)?;\n}\n"
    );
    assert_eq!(project.read("src/b.rs"), "fn b() {\n    four()?;\n}\n");

    // What is left is found again; enter goes to it.
    settle(cx);
    assert_eq!(
        lisp("(map (fn (p) (get p :match)) structural-items)", cx),
        r#"("two().unwrap()")"#
    );
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(!shown("structural", cx));
    assert_eq!(cursor(&ws, cx), (3, 5));

    // Up again, with the pattern and the replacement as they were, and
    // ctrl-u unchecks all.
    cx.simulate_keystrokes("space shift-r");
    settle(cx);
    assert_eq!(lisp("structural-field", cx), "find");
    assert_eq!(lisp("(length structural-items)", cx), "1");
    cx.simulate_keystrokes("ctrl-u");
    assert_eq!(lisp("structural-off", cx), "(0)");
    cx.simulate_keystrokes("ctrl-r");
    cx.run_until_parked();
    assert_eq!(message(&ws, cx), "Nothing to replace");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!shown("structural", cx));
}

#[gpui::test]
fn finds_files_and_searches_the_project(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("src/main.rs", "fn main() {\n    helper();\n}\n"),
        (
            "src/util/helper.rs",
            "pub fn helper() {\n    // the needle is here\n}\n",
        ),
        ("README.md", "# demo\n"),
    ]);
    let (ws, cx) = open_with(&[PICKER], &project, &["README.md"], cx);

    // Leader key opens the fuzzy finder; typing filters; enter opens.
    assert!(!shown("picker", cx));
    cx.simulate_keystrokes("space f");
    cx.run_until_parked();
    assert!(shown("picker", cx));
    assert_eq!(lisp("(length (picker-items))", cx), "3");
    cx.simulate_input("uhelp");
    cx.run_until_parked();
    assert_eq!(lisp("(picker-query)", cx), "\"uhelp\"");
    assert_eq!(
        lisp("(map (fn (item) (get item :label)) (picker-items))", cx),
        "(\"helper.rs\")"
    );
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(!shown("picker", cx));
    assert_eq!(
        active_file(&ws, cx),
        Some(project.path("src/util/helper.rs"))
    );
    // The keyboard is the editor's again.
    cx.simulate_keystrokes("g g");
    assert_eq!(cursor(&ws, cx), (1, 1));

    // ctrl-n and ctrl-p move through the list, round its ends, and what
    // was typed last time is gone.
    cx.simulate_keystrokes("cmd-p");
    cx.run_until_parked();
    assert_eq!(
        lisp("(list (picker-query) picker-selected)", cx),
        "(\"\" 0)"
    );
    cx.simulate_keystrokes("ctrl-n ctrl-n");
    cx.run_until_parked();
    assert_eq!(lisp("picker-selected", cx), "2");
    cx.simulate_keystrokes("ctrl-n ctrl-p down");
    cx.run_until_parked();
    assert_eq!(lisp("picker-selected", cx), "0");

    // Escape closes the finder and hands focus back to the editor.
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!shown("picker", cx));
    cx.simulate_keystrokes("shift-g");
    assert_eq!(cursor(&ws, cx), (3, 1));
    cx.simulate_keystrokes("g g");

    // The symbols of the project: with no language server running there
    // are none, and the picker stops looking.
    cx.simulate_keystrokes("space shift-s");
    cx.run_until_parked();
    assert_eq!(lisp("(picker-source-name)", cx), "symbols");
    cx.simulate_input("main");
    assert_eq!(lisp("picker-busy", cx), "true");
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    assert_eq!(lisp("picker-busy", cx), "false");
    assert_eq!(lisp("(picker-items)", cx), "nil");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();

    // Project search jumps to the matching line and column.
    cx.simulate_keystrokes("space /");
    cx.run_until_parked();
    cx.simulate_input("needle");
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    assert_eq!(
        lisp("(get (first (picker-items)) :detail)", cx),
        "\"src/util/helper.rs:2\""
    );
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(
        active_file(&ws, cx),
        Some(project.path("src/util/helper.rs"))
    );
    assert_eq!(cursor(&ws, cx), (2, 12));

    // ctrl-o returns to where the search started.
    cx.simulate_keystrokes("ctrl-o");
    assert_eq!(cursor(&ws, cx), (1, 1));

    // A list of places, as the references to a name are, is chosen from
    // in the same popup.
    let places = format!(
        "(list (list :path {a:?} :file \"src/main.rs\" :line 2 :col 5 :text \"helper();\")
               (list :path {b:?} :file \"README.md\" :line 1 :col 3 :text \"demo\"))",
        a = project.path("src/main.rs").display().to_string(),
        b = project.path("README.md").display().to_string(),
    );
    let places = cx.update(|_, cx| crate::script::eval(&places, cx).unwrap());
    cx.update(|window, cx| {
        ws.update(cx, |_, cx| {
            assert!(crate::script::run_hook(
                "locations",
                vec![places],
                window,
                cx
            ));
        })
    });
    cx.run_until_parked();
    assert!(shown("picker", cx));
    assert_eq!(lisp("(length (picker-items))", cx), "2");
    cx.simulate_input("demo");
    cx.run_until_parked();
    assert_eq!(lisp("(length (picker-items))", cx), "1");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(active_file(&ws, cx), Some(project.path("README.md")));
    assert_eq!(cursor(&ws, cx), (1, 3));
}

#[gpui::test]
fn navigates_the_file_tree(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        ("dir/inner.txt", "inner\n"),
        ("z.txt", "z\n"),
    ]);
    let (ws, cx) = open_with(&[TREE], &project, &["z.txt"], cx);
    let names =
        |cx: &mut VisualTestContext| lisp("(map (fn (entry) (get entry :name)) tree-entries)", cx);

    // Directories sort first: dir/, a.txt, z.txt. The tree is put away
    // until space e puts it up; the open file is revealed.
    assert_eq!(names(cx), r#"("dir" "a.txt" "z.txt")"#);
    assert!(!shown("tree", cx));
    cx.simulate_keystrokes("space e");
    cx.run_until_parked();
    assert!(shown("tree", cx));
    assert_eq!(lisp("(get (tree-entry) :name)", cx), "\"z.txt\"");
    cx.simulate_keystrokes("g g l");
    cx.run_until_parked();
    assert_eq!(names(cx), r#"("dir" "inner.txt" "a.txt" "z.txt")"#);
    cx.simulate_keystrokes("j enter");
    cx.run_until_parked();
    assert_eq!(active_file(&ws, cx), Some(project.path("dir/inner.txt")));

    // Opening a file moved focus to the editor, so vim keys edit again.
    cx.simulate_keystrokes("x");
    assert_eq!(text(&ws, cx), "nner\n");

    // h on a file goes to its directory, and on that folds it; G is the
    // last row, and space e from the tree puts it away, back to the editor.
    cx.simulate_keystrokes("space e h");
    cx.run_until_parked();
    assert_eq!(lisp("(get (tree-entry) :name)", cx), "\"dir\"");
    cx.simulate_keystrokes("h shift-g");
    cx.run_until_parked();
    assert_eq!(names(cx), r#"("dir" "a.txt" "z.txt")"#);
    assert_eq!(lisp("(get (tree-entry) :name)", cx), "\"z.txt\"");
    cx.simulate_keystrokes("space e");
    cx.run_until_parked();
    assert!(!shown("tree", cx));
    // q puts it away as well.
    cx.simulate_keystrokes("space e q");
    cx.run_until_parked();
    assert!(!shown("tree", cx));
    cx.simulate_keystrokes("x");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "ner\n");

    // A file that appears on disk is in the tree once the editor has
    // reason to look: here, a file being written. Going to the tree just
    // now revealed the open file, so dir/ is unfolded again.
    fs::write(project.path("b.txt"), "b\n").unwrap();
    cx.simulate_keystrokes(": w enter");
    cx.run_until_parked();
    assert_eq!(names(cx), r#"("dir" "inner.txt" "a.txt" "b.txt" "z.txt")"#);

    // ⌘B puts the tree away and back; put away while it has the keyboard,
    // it hands the keyboard to the editor.
    cx.simulate_keystrokes("cmd-shift-e");
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-b");
    cx.run_until_parked();
    assert!(!shown("tree", cx));
    cx.simulate_keystrokes("x");
    assert_eq!(text(&ws, cx), "er\n");
    cx.simulate_keystrokes("cmd-b");
    cx.run_until_parked();
    assert!(shown("tree", cx));
}

#[gpui::test]
fn the_file_tree_shows_what_git_says(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n"), ("dir/inner.txt", "inner\n")]);
    project.git_init();
    project.git(&["add", "-A"]);
    project.git(&["commit", "-q", "-m", "first"]);
    fs::write(project.path("dir/inner.txt"), "changed\n").unwrap();
    fs::write(project.path("new.txt"), "new\n").unwrap();

    let (_ws, cx) = open_with(&[TREE], &project, &[], cx);
    let mark = |name: &str, cx: &mut VisualTestContext| {
        let path = project.path(name).display().to_string();
        lisp(&format!("(get tree-marks {path:?})"), cx)
    };
    assert!(wait_for(cx, |cx| lisp("tree-marks", cx) != "nil"));
    // A changed file has git's letter, and the directory it is in an M.
    assert_eq!(mark("dir/inner.txt", cx), "\"M\"");
    assert_eq!(mark("dir", cx), "\"M\"");
    assert_eq!(mark("new.txt", cx), "\"?\"");
    assert_eq!(mark("a.txt", cx), "nil");
}

#[gpui::test]
fn the_file_tree_is_a_panel_like_any_other(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n"), ("b.txt", "b\n"), ("c.txt", "c\n")]);
    let (ws, cx) = open_with(&[TREE], &project, &[], cx);
    lisp("(show-panel 'tree)", cx);
    cx.run_until_parked();
    // `y` from the top of the tree, which is under the title bar.
    let click = |y: f32, cx: &mut VisualTestContext| {
        cx.simulate_click(point(px(40.), px(TITLE + y)), Modifiers::none());
        cx.run_until_parked();
    };
    let message = |cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, _| ws.message.clone().unwrap_or_default())
    };
    // Set a layout as the init file would: with no workspace behind it.
    let set_layout = |source: &str, cx: &mut VisualTestContext| {
        let result = cx.update(|_, cx| crate::script::eval(source, cx));
        cx.run_until_parked();
        result
            .map(|value| value.to_string())
            .map_err(|error| error.to_string())
    };

    // Its own layout: a 32px header, then 24px rows that open on a click.
    // The second row is b.txt.
    click(32. + 24. + 12., cx);
    assert_eq!(active_file(&ws, cx), Some(project.path("b.txt")));
    assert_eq!(lisp("tree-selected", cx), "1");

    // Another layout for it: a button where the header was, taller rows,
    // drawn from the same values the program keeps.
    let layout = r#"
        (set-layout 'tree
          (fn (panel)
            (col :width 'full :height 'full
              (text (str "Close " (path-name (get panel :root)))
                    :height 40 :on-click "workspace.close_tab")
              (rows tree-entries :grow true
                (fn (entry index)
                  (row :height 30 :width 'full
                       :bg (when (= index tree-selected) 'list-active)
                       :on-click (fn ()
                                   (tree-select index)
                                   (run "tree.open")
                                   (message "opened " (get entry :name)))
                    (when (get entry :dir) (text "/"))
                    (text (get entry :name))))))))"#;
    assert_eq!(set_layout(layout, cx), Ok("nil".to_string()));

    // Rows are now 30px under a 40px button: the first is a.txt. Its
    // click is a function, which runs a command and then says so, the
    // row's own values still at hand.
    click(40. + 15., cx);
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));
    assert_eq!(message(cx), "opened a.txt");
    click(40. + 60. + 15., cx);
    assert_eq!(active_file(&ws, cx), Some(project.path("c.txt")));
    assert_eq!(message(cx), "opened c.txt");
    // The button runs a command by its name.
    assert_eq!(ws.read_with(cx, |ws, _| ws.tabs().len()), 3);
    click(20., cx);
    assert_eq!(ws.read_with(cx, |ws, _| ws.tabs().len()), 2);

    // A layout that fails is drawn as its error, row by row or whole; one
    // that tries to do more than describe is refused; one that never ends
    // is cut short. None of it takes the editor down, and the next layout
    // works.
    for broken in [
        "(set-layout 'tree (fn (panel) (col (rows tree-entries (fn (entry) (car 5))))))",
        "(set-layout 'tree (fn (panel) (nope)))",
        "(set-layout 'tree (fn (panel) 5))",
        "(set-layout 'tree (fn (panel) (message \"drawn\") (col)))",
        "(set-layout 'tree (fn (panel) (while true)))",
    ] {
        assert_eq!(set_layout(broken, cx), Ok("nil".to_string()), "{broken}");
        click(40. + 15., cx);
    }
    assert_eq!(cx.update(|_, cx| crate::script::take_message(cx)), None);
    assert_eq!(set_layout(layout, cx), Ok("nil".to_string()));
    click(40. + 30. + 15., cx);
    assert_eq!(active_file(&ws, cx), Some(project.path("b.txt")));

    // What is not a panel, or not a function, is not a layout.
    assert_eq!(
        set_layout("(set-layout 'git (fn (panel) (col)))", cx),
        Err("1:1: git is not a panel (tree)".to_string())
    );
    assert_eq!(
        set_layout("(set-layout 'tree 5)", cx),
        Err("1:1: set-layout: expected a function, got 5".to_string())
    );

    // Running the init file again forgets the panels: an editor with no
    // init file has none. A click where the tree was lands in the editor.
    let ran = cx.update(|_, cx| crate::script::run_init(&project.path("nope.mlisp"), cx));
    assert!(!ran);
    cx.run_until_parked();
    assert_eq!(
        set_layout("(set-layout 'tree (fn (panel) (col)))", cx),
        Err("1:1: tree is not a panel ()".to_string())
    );
}

#[gpui::test]
fn scripts_change_keys_and_options(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one two\n"), ("b.txt", "b\n")]);
    let (ws, cx) = open_with(&[TREE], &project, &["a.txt", "b.txt"], cx);
    let message = |cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, _| ws.message.clone().unwrap_or_default())
    };
    // Type `:eval <source>` as a user would.
    let eval = |source: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(":");
        cx.simulate_input(&format!("eval {source}"));
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        ws.read_with(cx, |ws, _| ws.message.clone().unwrap_or_default())
    };
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));

    // The command line shows what a form came to.
    assert_eq!(eval("(+ 1 2)", cx), "3");
    assert_eq!(eval("(defn twice (n) (* 2 n))", cx), "twice");
    // The interpreter is one for the session: twice is still there.
    assert_eq!(eval("(twice 21)", cx), "42");

    // An editor key, in two modes at once.
    assert_eq!(
        eval(
            r#"(bind '(normal visual) "<Space>n" "workspace.next_tab")"#,
            cx
        ),
        "nil"
    );
    cx.simulate_keystrokes("space n");
    assert_eq!(active_file(&ws, cx), Some(project.path("b.txt")));
    cx.simulate_keystrokes("space n");
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));

    // An engine command, keys for keys, and a key taken away.
    eval(r#"(bind :normal "Q" "operator.delete")"#, cx);
    cx.simulate_keystrokes("shift-q w");
    assert_eq!(text(&ws, cx), "two\n");
    eval(r#"(bind-keys "normal" "U" "dw")"#, cx);
    cx.simulate_keystrokes("shift-u");
    assert_eq!(text(&ws, cx), "\n");
    assert_eq!(eval(r#"(unbind 'normal "gt")"#, cx), "true");
    assert_eq!(eval(r#"(unbind 'normal "gt")"#, cx), "false");
    cx.simulate_keystrokes("g t");
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));

    // A panel's key.
    eval(r#"(bind 'tree "x" "tree.close")"#, cx);
    cx.simulate_keystrokes("space e");
    cx.run_until_parked();
    cx.simulate_keystrokes("x");
    cx.run_until_parked();
    cx.simulate_keystrokes("i h i escape");
    assert_eq!(text(&ws, cx), "hi\n");

    // A shortcut of the window's, which works wherever the keyboard is,
    // and stops working when it is taken away.
    assert_eq!(
        eval(r#"(bind 'app "cmd-shift-j" "workspace.next_tab")"#, cx),
        "nil"
    );
    cx.simulate_keystrokes("cmd-shift-j");
    assert_eq!(active_file(&ws, cx), Some(project.path("b.txt")));
    cx.simulate_keystrokes("space e");
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-shift-j");
    cx.run_until_parked();
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));
    assert_eq!(eval(r#"(unbind 'app "cmd-shift-j")"#, cx), "true");
    assert_eq!(eval(r#"(unbind 'app "cmd-shift-j")"#, cx), "false");
    cx.simulate_keystrokes("cmd-shift-j");
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));

    // Options, and something to say.
    eval("(set-option 'font-size 18.5)", cx);
    eval(r#"(set-option 'font-family "Menlo")"#, cx);
    cx.update(|_, cx| {
        let settings = cx.global::<crate::Settings>();
        assert_eq!(settings.font_size, 18.5);
        assert_eq!(settings.font_family.as_deref(), Some("Menlo"));
    });

    // The rest's size is the theme's `rem`, which a theme put on again
    // keeps; nil gives the theme's own back.
    let ui_font_size = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| gpui::component::Theme::global(cx).font_size)
    };
    eval("(set-option 'ui-font-size 20)", cx);
    assert_eq!(ui_font_size(cx), px(20.));
    eval("(set-option 'theme nil)", cx);
    assert_eq!(ui_font_size(cx), px(20.));
    eval("(set-option 'ui-font-size nil)", cx);
    assert_eq!(ui_font_size(cx), px(16.));
    cx.update(|_, cx| assert_eq!(cx.global::<crate::Settings>().ui_font_size, None));
    assert_eq!(
        eval("(set-option 'ui-font-size -1)", cx),
        "1:1: -1 is no size for a font"
    );

    // The font's other settings, and the terminal's own.
    eval("(set-option 'line-height 1.25)", cx);
    eval("(set-option 'font-weight 'medium)", cx);
    eval(
        r#"(set-option 'font-features '("ss01" ("cv01" 2) ("calt" true)))"#,
        cx,
    );
    eval("(set-option 'ligatures false)", cx);
    eval(
        r#"(set-option 'font-fallbacks '("PingFang TC" "Apple Color Emoji"))"#,
        cx,
    );
    eval(r#"(set-option 'terminal-font-size 12)"#, cx);
    cx.update(|_, cx| {
        let settings = cx.global::<crate::Settings>();
        assert_eq!(settings.line_height, 1.25);
        let font = settings.editor_font(&"Mono".into());
        assert_eq!(font.family.as_ref(), "Menlo");
        assert_eq!(font.weight, FontWeight::MEDIUM);
        assert_eq!(
            font.features.tag_value_list(),
            [
                ("ss01".into(), 1),
                ("cv01".into(), 2),
                ("calt".into(), 0),
                ("liga".into(), 0)
            ]
        );
        assert_eq!(
            font.fallbacks.unwrap().fallback_list(),
            ["PingFang TC", "Apple Color Emoji"]
        );
        // The editor's family and weight, at a size of its own.
        let terminal = settings.terminal_font(&"Mono".into());
        assert_eq!(terminal.family.as_ref(), "Menlo");
        assert_eq!(terminal.weight, FontWeight::MEDIUM);
        assert_eq!(settings.terminal_font_size(), 12.);
        assert_eq!(settings.terminal_line_height, 1.4);
    });
    eval(r#"(set-option 'terminal-font-family "Iosevka Term")"#, cx);
    eval("(set-option 'font-weight 300)", cx);
    eval("(set-option 'terminal-font-size nil)", cx);
    eval("(set-option 'font-features nil)", cx);
    eval("(set-option 'ligatures true)", cx);
    eval("(set-option 'line-height nil)", cx);
    cx.update(|_, cx| {
        let settings = cx.global::<crate::Settings>();
        let terminal = settings.terminal_font(&"Mono".into());
        assert_eq!(terminal.family.as_ref(), "Iosevka Term");
        assert_eq!(terminal.weight, FontWeight::LIGHT);
        assert!(terminal.features.tag_value_list().is_empty());
        assert_eq!(settings.terminal_font_size(), 18.5);
        assert_eq!(settings.line_height, crate::Settings::LINE_HEIGHT);
    });
    assert_eq!(
        eval("(set-option 'line-height 0.5)", cx),
        "1:1: 0.5 is no line height (1 to 4)"
    );
    assert_eq!(
        eval("(set-option 'font-weight 'heavy)", cx),
        "1:1: heavy is no font weight (100 to 900, thin extra-light light normal medium semibold bold extra-bold black)"
    );
    assert_eq!(
        eval(r#"(set-option 'font-features '("ligatures"))"#, cx),
        "1:1: \"ligatures\" is no OpenType feature tag"
    );
    cx.update(|_, cx| {
        let settings = cx.global::<crate::Settings>();
        assert_eq!(settings.line_height, crate::Settings::LINE_HEIGHT);
        assert_eq!(settings.font_weight, FontWeight::LIGHT);
    });
    assert_eq!(
        eval(r#"(do (message "size " 18.5) 'ignored)"#, cx),
        "size 18.5"
    );

    // Mistakes are explained, and change nothing.
    assert_eq!(
        eval(r#"(bind 'normal "X" "no.such_command")"#, cx),
        "1:1: there is no command no.such_command"
    );
    assert_eq!(
        eval(r#"(bind 'nomal "X" "tree.close")"#, cx),
        "1:1: nomal is neither a mode (normal visual operator insert), app, nor a panel (tree)"
    );
    assert_eq!(
        eval(r#"(bind 'app "cmd-nope-j" "tree.close")"#, cx),
        "1:1: \"cmd-nope-j\" is no shortcut: in app they are written like cmd-shift-p"
    );
    assert_eq!(
        eval(r#"(bind-keys 'tree "X" "j")"#, cx),
        "1:1: keys stand for other keys only in an editor mode, not in tree"
    );
    assert_eq!(
        eval("(set-option 'font-sise 12)", cx),
        "1:1: font-sise is not an option (font-size ui-font-size font-family line-height font-weight font-features ligatures font-fallbacks terminal-font-family terminal-font-size terminal-line-height terminal-split lsp key-timeout auto-pairs format-on-save code-actions-on-save format-on-type tab-width relative-number scroll-off cursor-line color-column wrap text-width inlay-hints code-lens semantic-tokens document-colors linked-editing indent-guides whitespace sticky-scroll injections git-gutter undo-file recovery recovery-delay recovery-max-size theme project-env med-examples-dir)"
    );
    assert_eq!(
        eval("(set-option 'font-size 0)", cx),
        "1:1: 0 is no size for a font"
    );
    assert_eq!(eval("(car", cx), "1:1: this ( is never closed");
    // A program that never ends is stopped; the editor carries on.
    assert_eq!(
        eval("(while true)", cx),
        "1:1: stopped after 10000000 steps"
    );
    assert_eq!(eval("(twice 2)", cx), "4");
    assert_eq!(message(cx), "4");
}

/// The real window: the workspace inside gpui's root, whose own keys
/// (`tab` moves focus) come before the views'.
#[gpui::test]
fn tab_reaches_the_editor_in_a_real_window(cx: &mut TestAppContext) {
    use gpui::AppContext as _;
    let project = Project::new(&[("a.rs", "fn main() {\n}\n")]);
    cx.update(|cx| {
        crate::init(cx);
        cx.global_mut::<crate::Settings>().lsp = false;
        bind_example_keys(cx);
    });
    let root = project.0.clone();
    let files = vec![project.path("a.rs")];
    let mut workspace = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let ws = cx.new(|cx| Workspace::new(root, files, window, cx));
        workspace = Some(ws.clone());
        gpui::base::Root::new(ws, window, cx)
    });
    let ws = workspace.unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes("j o tab x escape");
    assert_eq!(text(&ws, cx), "fn main() {\n}\n    x\n");
}

#[gpui::test]
fn the_tab_width_option_is_every_files(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.mlisp", "(a\n  b)\n")]);
    let (ws, cx) = open(&project, &["a.mlisp"], cx);

    // By the language, and the file's own indentation: 2.
    cx.simulate_keystrokes("o tab x escape");
    assert_eq!(text(&ws, cx), "(a\n  x\n  b)\n");

    // The option, in a file already open: `Tab` and `>>` both.
    assert_eq!(lisp("(set-option 'tab-width 4)", cx), "nil");
    cx.simulate_keystrokes("u o tab x escape");
    assert_eq!(text(&ws, cx), "(a\n    x\n  b)\n");
    cx.simulate_keystrokes("u g g > >");
    assert_eq!(text(&ws, cx), "    (a\n  b)\n");

    // nil goes back to the file's own.
    assert_eq!(lisp("(set-option 'tab-width nil)", cx), "nil");
    cx.simulate_keystrokes("u > >");
    assert_eq!(text(&ws, cx), "  (a\n  b)\n");

    for bad in ["0", "17", "\"4\""] {
        let source = format!("(set-option 'tab-width {bad})");
        assert!(
            cx.update(|_, cx| crate::script::eval(&source, cx)).is_err(),
            "{bad}"
        );
    }
    assert_eq!(
        cx.update(|_, cx| cx.global::<crate::Settings>().tab_width),
        None
    );
}

#[test]
fn relative_line_numbers_count_from_the_cursor() {
    use crate::editor::line_number;
    // Off: every line its own number.
    assert_eq!(line_number(0, 4, false, 3), "  1");
    assert_eq!(line_number(4, 4, false, 3), "  5");
    // On: the distance, either way; the cursor's line keeps its number.
    assert_eq!(line_number(0, 4, true, 3), "  4");
    assert_eq!(line_number(4, 4, true, 3), "  5");
    assert_eq!(line_number(9, 4, true, 3), "  5");
    assert_eq!(line_number(1203, 0, true, 4), "1203");
}

#[gpui::test]
fn the_relative_number_option(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n")]);
    let (_ws, cx) = open(&project, &["a.txt"], cx);
    let relative = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| cx.global::<crate::Settings>().relative_number)
    };
    assert!(!relative(cx));
    assert_eq!(lisp("(set-option 'relative-number true)", cx), "nil");
    assert!(relative(cx));
    assert_eq!(lisp("(set-option 'relative-number nil)", cx), "nil");
    assert!(!relative(cx));
    let bad = "(set-option 'relative-number 1)";
    assert!(cx.update(|_, cx| crate::script::eval(bad, cx)).is_err());
}

#[gpui::test]
fn a_tab_has_options_of_its_own(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.mlisp", "(a\n  b)\n"), ("b.mlisp", "(b\n  c)\n")]);
    let (ws, cx) = open(&project, &["a.mlisp"], cx);
    assert_eq!(eval_in(&ws, "(buffer-language)", cx), r#""mlisp""#);

    // This tab's width is 4, over the language's 2 and over every tab's 8.
    assert_eq!(lisp("(set-option 'tab-width 8)", cx), "nil");
    assert_eq!(eval_in(&ws, "(set-buffer-option 'tab-width 4)", cx), "nil");
    cx.simulate_keystrokes("o tab x escape");
    assert_eq!(text(&ws, cx), "(a\n    x\n  b)\n");
    // Brackets close as they are typed, but not in this tab.
    assert_eq!(
        eval_in(&ws, "(set-buffer-option 'auto-pairs false)", cx),
        "nil"
    );
    cx.simulate_keystrokes("u o ( escape");
    assert_eq!(text(&ws, cx), "(a\n(\n  b)\n");
    cx.simulate_keystrokes("u");

    // Another tab goes by every tab's.
    cx.simulate_keystrokes(": e space b . m l i s p enter");
    assert_eq!(active_file(&ws, cx), Some(project.path("b.mlisp")));
    cx.simulate_keystrokes("o tab x escape");
    assert_eq!(text(&ws, cx), "(b\n        x\n  c)\n");
    cx.simulate_keystrokes("u o ( escape");
    assert_eq!(text(&ws, cx), "(b\n()\n  c)\n");

    // The first keeps its own, until they are reset.
    cx.simulate_keystrokes(": e space a . m l i s p enter");
    cx.simulate_keystrokes("o tab x escape");
    assert_eq!(text(&ws, cx), "(a\n    x\n  b)\n");
    assert_eq!(eval_in(&ws, "(reset-buffer-option 'tab-width)", cx), "nil");
    assert_eq!(eval_in(&ws, "(reset-buffer-option 'auto-pairs)", cx), "nil");
    cx.simulate_keystrokes("u o tab ( escape");
    assert_eq!(text(&ws, cx), "(a\n        ()\n  b)\n");

    // The ones shown as it is drawn, and read as it is saved.
    let options = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            let editor = ws.active_editor().unwrap().read(cx);
            (editor.relative_number(cx), editor.format_on_save(cx))
        })
    };
    assert_eq!(lisp("(set-option 'relative-number true)", cx), "nil");
    assert_eq!(options(&ws, cx), (true, false));
    eval_in(&ws, "(set-buffer-option 'relative-number false)", cx);
    eval_in(&ws, "(set-buffer-option 'format-on-save true)", cx);
    assert_eq!(options(&ws, cx), (false, true));
    cx.simulate_keystrokes(": e space b . m l i s p enter");
    assert_eq!(options(&ws, cx), (true, false));

    // Only the options a file can have its own of, with values they take.
    for (bad, said) in [
        (
            "(set-buffer-option 'font-size 16)",
            "not an option a tab has",
        ),
        ("(reset-buffer-option 'lsp)", "not an option a tab has"),
        ("(set-buffer-option 'tab-width 0)", "no width for a tab"),
        ("(set-buffer-option 'tab-width nil)", "expected"),
        (
            "(set-buffer-option 'relative-number 1)",
            "expected true or false",
        ),
    ] {
        let message = eval_in(&ws, bad, cx);
        assert!(message.contains(said), "{bad}: {message}");
    }
    // A program with no workspace, as the init file, has no tab to change.
    let none = cx.update(|_, cx| crate::script::eval("(set-buffer-option 'tab-width 4)", cx));
    assert!(none.unwrap_err().to_string().contains("there is no tab up"));
}

#[gpui::test]
fn the_init_file_gives_options_by_language(cx: &mut TestAppContext) {
    // As the docs have it: a hook of the init file's, told of every file
    // that comes up, the first one too.
    let project = Project::new(&[("a.mlisp", "(a\n  b)\n"), ("b.txt", "bee\n")]);
    let init = r#"
        (def languages nil)
        (add-hook 'buffer-entered
          (fn (path)
            (set! languages (cons (buffer-language) languages))
            (when (= (buffer-language) "mlisp")
              (set-buffer-option 'tab-width 3))))"#;
    let (ws, cx) = open_with(&[init], &project, &["a.mlisp"], cx);
    cx.simulate_keystrokes("o tab x escape");
    assert_eq!(text(&ws, cx), "(a\n   x\n  b)\n");

    // A file with no language is "text", as the status bar has it, and
    // keeps every tab's width: 4 here, as the file is indented by nothing.
    cx.simulate_keystrokes(": e space b . t x t enter");
    assert_eq!(lisp("languages", cx), r#"("text" "mlisp")"#);
    assert_eq!(message(&ws, cx), "");
    cx.simulate_keystrokes("o tab x escape");
    assert_eq!(text(&ws, cx), "bee\n    x\n");
}

#[gpui::test]
fn on_filetype_runs_for_files_of_its_types(cx: &mut TestAppContext) {
    // By extension, whatever language med reads the file as, and by
    // language; each called with the path of the file entered.
    let project = Project::new(&[
        ("top.v", "a <= b;\n"),
        ("b.txt", "bee\n"),
        ("c.mlisp", "(c)\n"),
    ]);
    let init = r#"
        (def seen nil)
        (on-filetype '(".V" sv)
          (fn (path)
            (set! seen (cons (path-name path) seen))
            (set-buffer-option 'ligatures false)))
        (on-filetype "mlisp" (fn (path) (set! seen (cons "lisp" seen))))"#;
    let (ws, cx) = open_with(&[init], &project, &["top.v"], cx);
    let ligatures = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            ws.active_editor().unwrap().read(cx).ligatures(cx)
        })
    };
    assert_eq!(lisp("seen", cx), r#"("top.v")"#);
    assert!(!ligatures(&ws, cx));

    // Other files keep every tab's.
    cx.simulate_keystrokes(": e space b . t x t enter");
    assert!(ligatures(&ws, cx));
    cx.simulate_keystrokes(": e space c . m l i s p enter");
    assert_eq!(lisp("seen", cx), r#"("lisp" "top.v")"#);
    assert!(ligatures(&ws, cx));

    // The tab keeps its own, and its font says so.
    cx.simulate_keystrokes(": e space t o p . v enter");
    assert!(!ligatures(&ws, cx));
    cx.update(|_, cx| {
        let font = cx
            .global::<crate::Settings>()
            .editor_font_with(&"Mono".into(), false);
        assert_eq!(
            font.features.tag_value_list(),
            [("calt".into(), 0), ("liga".into(), 0)]
        );
    });
    assert_eq!(eval_in(&ws, "(reset-buffer-option 'ligatures)", cx), "nil");
    assert!(ligatures(&ws, cx));

    for (bad, said) in [
        (
            "(on-filetype \"\" (fn (p) p))",
            "a file type cannot be empty",
        ),
        ("(on-filetype '(1) (fn (p) p))", "expected a file type"),
        ("(on-filetype \"v\" 1)", "expected a function"),
    ] {
        let message = eval_in(&ws, bad, cx);
        assert!(message.contains(said), "{bad}: {message}");
    }
}

#[gpui::test]
fn the_view_keeps_lines_about_the_cursor(cx: &mut TestAppContext) {
    let text: String = (0..200).map(|n| format!("{n}\n")).collect();
    let project = Project::new(&[("a.txt", text.as_str())]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let view = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            let editor = ws.active_editor().unwrap().read(cx);
            let line = editor.buf.line_of(editor.vim.cursor);
            let (top, visible) = editor.view();
            (top, visible, line)
        })
    };
    let (_, visible, _) = view(&ws, cx);
    assert!(visible >= 12, "{visible} lines on screen");
    assert_eq!(lisp("(set-option 'scroll-off 5)", cx), "nil");

    // Down to the last line on screen: the view goes on, 5 lines past it.
    let keys = |count: usize, key: &str| {
        let digits: Vec<String> = count.to_string().chars().map(String::from).collect();
        format!("{} {key}", digits.join(" "))
    };
    cx.simulate_keystrokes(&keys(visible - 1, "j"));
    assert_eq!(view(&ws, cx), (5, visible, visible - 1));

    // `ctrl-e` takes the cursor along 5 lines below the top, and `L` stops
    // 5 above the bottom: neither has the view scroll back.
    cx.simulate_keystrokes("g g ctrl-e");
    assert_eq!(view(&ws, cx), (1, visible, 6));
    cx.simulate_keystrokes("shift-l");
    assert_eq!(view(&ws, cx), (1, visible, visible - 5));
    cx.simulate_keystrokes("shift-h");
    assert_eq!(view(&ws, cx), (1, visible, 6));

    // This tab's own: none at all.
    eval_in(&ws, "(set-buffer-option 'scroll-off 0)", cx);
    cx.simulate_keystrokes("shift-l");
    assert_eq!(view(&ws, cx), (1, visible, visible));
    eval_in(&ws, "(reset-buffer-option 'scroll-off)", cx);
    cx.simulate_keystrokes("shift-l");
    assert_eq!(view(&ws, cx), (1, visible, visible - 5));

    for bad in ["-1", "1000", "true"] {
        let source = format!("(set-option 'scroll-off {bad})");
        assert!(
            cx.update(|_, cx| crate::script::eval(&source, cx)).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn lines_wrap_where_a_char_no_longer_fits() {
    use crate::editor::wrap_breaks;
    assert_eq!(wrap_breaks("", 4, 5), [0]);
    assert_eq!(wrap_breaks("abcd", 4, 5), [0]);
    // A row filled: the place after the end is on one more.
    assert_eq!(wrap_breaks("abcde", 4, 5), [0, 5]);
    assert_eq!(wrap_breaks("abcdef", 4, 5), [0, 5]);
    assert_eq!(wrap_breaks("abcdefghijk", 4, 5), [0, 5, 10]);
    // A tab to its stop, from the start of the line: 4 cells, then `a`.
    assert_eq!(wrap_breaks("\tab", 4, 5), [0, 2]);
    // A wide char that does not fit goes on whole; one wider than a row
    // has a row of its own.
    assert_eq!(wrap_breaks("ab中", 4, 3), [0, 2]);
    assert_eq!(wrap_breaks("中", 4, 1), [0, 1]);
}

#[test]
fn indent_guides_go_by_the_lines_indents() {
    use crate::editor::{block_guide, indent_cells, line_indents};
    assert_eq!(indent_cells("    x", 4), Some(4));
    assert_eq!(indent_cells("\t\tx", 4), Some(8));
    assert_eq!(indent_cells("  \tx", 4), Some(4));
    assert_eq!(indent_cells("x", 4), Some(0));
    assert_eq!(indent_cells("   ", 4), None);
    assert_eq!(indent_cells("", 4), None);

    // A blank line takes the less of the lines either side; one at the
    // start or end of what is looked at, the margin.
    let raw = [
        None,
        Some(0),
        Some(4),
        None,
        Some(8),
        None,
        Some(4),
        Some(0),
        None,
    ];
    assert_eq!(line_indents(&raw), [0, 0, 4, 4, 8, 4, 4, 0, 0]);

    //   0 fn f() {
    //   1     if x {
    //   2         y();
    //   3
    //   4         z();
    //   5     }
    //   6 }
    let indents = line_indents(&[Some(0), Some(4), Some(8), None, Some(8), Some(4), Some(0)]);
    // In the `if`'s block, blank line and all: the guide at column 4.
    assert_eq!(block_guide(&indents, 2, 4), Some((4, 2, 4)));
    assert_eq!(block_guide(&indents, 3, 4), Some((4, 2, 4)));
    // On the `if` line: the function's block, at column 0.
    assert_eq!(block_guide(&indents, 1, 4), Some((0, 1, 5)));
    // At the margin: none.
    assert_eq!(block_guide(&indents, 0, 4), None);
    // An indent between steps belongs to the step below it.
    assert_eq!(block_guide(&[0, 6, 6, 0], 1, 4), Some((4, 1, 2)));
}

#[test]
fn color_columns_are_a_cell_wide_down_the_text() {
    use crate::editor::column_bands;
    use gpui::{Bounds, point, size};
    let text = Bounds::new(point(px(40.), px(0.)), size(px(800.), px(600.)));
    let cell = px(10.);
    let lefts = |columns: &[usize], scroll: f32| -> Vec<f32> {
        column_bands(columns, text, cell, px(scroll))
            .iter()
            .map(|band| {
                assert_eq!(
                    (band.size.width, band.top(), band.size.height),
                    (cell, px(0.), px(600.))
                );
                f32::from(band.left())
            })
            .collect()
    };
    // Column 1 is the first cell; 80 the 80th.
    assert_eq!(lefts(&[1, 80], 0.), [40., 830.]);
    // Scrolled sideways, they go with the text, and off it are not drawn.
    assert_eq!(lefts(&[1, 80], 100.), [730.]);
    assert_eq!(lefts(&[200], 0.), Vec::<f32>::new());
}

#[gpui::test]
fn the_cursor_line_and_color_column_options(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n"), ("b.txt", "b\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let options = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            let editor = ws.active_editor().unwrap().read(cx);
            (editor.cursor_line(cx), editor.color_columns(cx))
        })
    };
    // The line marked, no column: as before there were options.
    assert_eq!(options(&ws, cx), (true, vec![]));
    assert_eq!(lisp("(set-option 'cursor-line false)", cx), "nil");
    assert_eq!(lisp("(set-option 'color-column 80)", cx), "nil");
    assert_eq!(options(&ws, cx), (false, vec![80]));
    assert_eq!(lisp("(set-option 'color-column '(80 120))", cx), "nil");
    assert_eq!(options(&ws, cx), (false, vec![80, 120]));

    // This tab's own; nil is none of its own, until it is reset.
    eval_in(&ws, "(set-buffer-option 'cursor-line true)", cx);
    eval_in(&ws, "(set-buffer-option 'color-column nil)", cx);
    assert_eq!(options(&ws, cx), (true, vec![]));
    cx.simulate_keystrokes(": e space b . t x t enter");
    assert_eq!(options(&ws, cx), (false, vec![80, 120]));
    cx.simulate_keystrokes(": e space a . t x t enter");
    eval_in(&ws, "(reset-buffer-option 'color-column)", cx);
    assert_eq!(options(&ws, cx), (true, vec![80, 120]));

    for bad in ["0", "1000", "'(80 \"x\")", "true"] {
        let source = format!("(set-option 'color-column {bad})");
        assert!(
            cx.update(|_, cx| crate::script::eval(&source, cx)).is_err(),
            "{bad}"
        );
    }

    // The kinds of code action made before a file is written: one, a
    // list, or none; a tab's own over every tab's.
    let kinds = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            ws.active_editor()
                .unwrap()
                .read(cx)
                .code_actions_on_save(cx)
        })
    };
    assert!(kinds(&ws, cx).is_empty());
    let fix_all = "(set-option 'code-actions-on-save \"source.fixAll\")";
    assert_eq!(lisp(fix_all, cx), "nil");
    assert_eq!(kinds(&ws, cx), ["source.fixAll"]);
    let both = "(set-option 'code-actions-on-save '(\"source.organizeImports\" \"source.fixAll\"))";
    assert_eq!(lisp(both, cx), "nil");
    assert_eq!(kinds(&ws, cx), ["source.organizeImports", "source.fixAll"]);
    eval_in(&ws, "(set-buffer-option 'code-actions-on-save nil)", cx);
    assert!(kinds(&ws, cx).is_empty());
    eval_in(&ws, "(reset-buffer-option 'code-actions-on-save)", cx);
    assert_eq!(kinds(&ws, cx).len(), 2);
    let bad = "(set-option 'code-actions-on-save 3)";
    assert!(cx.update(|_, cx| crate::script::eval(bad, cx)).is_err());
}

#[gpui::test]
fn undo_goes_on_where_the_file_was_left(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n"), ("crlf.txt", "x\r\ny\r\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let undo = project.path(".state/undo");
    cx.update(|_, cx| cx.global_mut::<crate::Settings>().undo_dir = Some(undo.clone()));
    let kept = |name: &str| crate::undo_file::path_for(&undo, &project.path(name));
    // Closed, whatever was not saved, and opened again.
    let reopen = |name: &str, cx: &mut VisualTestContext| {
        cx.simulate_input(":bd!");
        cx.simulate_keystrokes("enter");
        cx.simulate_input(&format!(":e {name}"));
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
    };

    // Off, as at first: nothing is kept.
    cx.simulate_keystrokes("A space t w o escape : w enter");
    assert!(!kept("a.txt").exists());
    reopen("a.txt", cx);
    cx.simulate_keystrokes("u");
    assert_eq!(text(&ws, cx), "one two\n");

    // On: two saves, and the file closed and opened again.
    assert_eq!(lisp("(set-option 'undo-file true)", cx), "nil");
    cx.simulate_keystrokes("A space t h r e e escape : w enter");
    cx.simulate_keystrokes("A space f o u r escape : w enter");
    assert!(kept("a.txt").exists());
    reopen("a.txt", cx);
    assert_eq!(text(&ws, cx), "one two three four\n");
    assert!(!dirty(&ws, cx));
    cx.simulate_keystrokes("u");
    assert_eq!(text(&ws, cx), "one two three\n");
    cx.simulate_keystrokes("u");
    assert_eq!(text(&ws, cx), "one two\n");
    // What came before the option was on is not there.
    cx.simulate_keystrokes("u");
    assert_eq!(text(&ws, cx), "one two\n");
    cx.simulate_keystrokes("ctrl-r ctrl-r");
    assert_eq!(text(&ws, cx), "one two three four\n");
    assert!(!dirty(&ws, cx));

    // Saved in the middle of an insert: that much of it is a step.
    assert_eq!(lisp(r#"(bind 'app "cmd-s" "workspace.save")"#, cx), "nil");
    cx.simulate_keystrokes("A space f i v e cmd-s space s i x escape");
    let disk = fs::read_to_string(project.path("a.txt")).unwrap();
    assert_eq!(disk, "one two three four five\n");
    // What came after is not saved, and goes.
    reopen("a.txt", cx);
    assert_eq!(text(&ws, cx), "one two three four five\n");
    cx.simulate_keystrokes("u");
    assert_eq!(text(&ws, cx), "one two three four\n");

    // Changed elsewhere since: what was kept is of another text.
    fs::write(project.path("a.txt"), "changed\n").unwrap();
    reopen("a.txt", cx);
    cx.simulate_keystrokes("u");
    assert_eq!(text(&ws, cx), "changed\n");

    // Line endings as the file has them, the history as the buffer does.
    reopen("crlf.txt", cx);
    cx.simulate_keystrokes("A z escape : w enter");
    assert_eq!(
        fs::read_to_string(project.path("crlf.txt")).unwrap(),
        "xz\r\ny\r\n"
    );
    reopen("crlf.txt", cx);
    cx.simulate_keystrokes("u");
    assert_eq!(text(&ws, cx), "x\ny\n");

    // Nonsense where a history should be: the file opens as any other.
    fs::write(kept("crlf.txt"), "{ not json").unwrap();
    reopen("crlf.txt", cx);
    assert_eq!(text(&ws, cx), "xz\ny\n");
    cx.simulate_keystrokes("u");
    assert_eq!(text(&ws, cx), "xz\ny\n");
    assert!(!dirty(&ws, cx));
}

#[gpui::test]
fn wrapped_lines_scroll_and_click_by_rows(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n"), ("b.txt", "b\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let editor = ws.read_with(cx, |ws, _| ws.active_editor().unwrap().clone());
    let view = |cx: &mut VisualTestContext| editor.read_with(cx, |e, _| e.wrapped_view());
    assert_eq!(lisp("(set-option 'wrap true)", cx), "nil");
    cx.simulate_keystrokes("l h");
    let (Some(cells), _, _) = view(cx) else {
        panic!("not wrapped");
    };
    let (_, visible) = editor.read_with(cx, |e, _| e.view());
    assert!(cells > 10 && visible > 10, "{cells} cells, {visible} rows");

    // A line taller than the view, then 40 lines of 3 rows each.
    let tall: String = "t".repeat(cells * (visible + 5));
    let mut text = format!("{tall}\n");
    for n in 0..40 {
        let c = (b'a' + n % 26) as char;
        text += &format!("{}\n", c.to_string().repeat(cells * 5 / 2));
    }
    editor.update(cx, |e, cx| e.replace_text(&text, cx));

    // `gj` and `gk` by rows of the view; `j` by lines.
    cx.simulate_keystrokes("g g 0 l g j");
    assert_eq!(editor.read_with(cx, |e, _| e.vim.cursor), cells + 1);
    cx.simulate_keystrokes("g k");
    assert_eq!(editor.read_with(cx, |e, _| e.vim.cursor), 1);
    cx.simulate_keystrokes("j");
    let second = editor.read_with(cx, |e, _| e.buf.line_start(1) + 1);
    assert_eq!(editor.read_with(cx, |e, _| e.vim.cursor), second);

    // The end of the tall line is on screen, its start not.
    cx.simulate_keystrokes("g g $");
    let (_, top, rows) = view(cx);
    assert!(top.0 == 0 && top.1 > 0, "{top:?}");
    assert!(rows.is_some(), "the cursor is off screen");

    // Down the 3-row lines, 2 rows kept below the cursor all the way.
    assert_eq!(lisp("(set-option 'scroll-off 2)", cx), "nil");
    for _ in 0..20 {
        cx.simulate_keystrokes("j");
        let (_, _, rows) = view(cx);
        let rows = rows.expect("the cursor is off screen");
        assert!(rows + 2 < visible, "{rows} rows down of {visible}");
    }

    // `ctrl-e` goes a row down, and stays there: the cursor goes with it.
    cx.simulate_keystrokes("g g");
    let (_, top, _) = view(cx);
    assert_eq!(top, (0, 0));
    cx.simulate_keystrokes("ctrl-e ctrl-e");
    let (_, top, rows) = view(cx);
    assert_eq!(top, (0, 2));
    assert!(rows.is_some_and(|rows| rows >= 2), "{rows:?}");

    // `H` and `L` stop short of the edges by the margin, and do not move
    // the view; flash and paging see every line wholly on screen.
    cx.simulate_keystrokes("2 0 G");
    let (_, top, _) = view(cx);
    assert!(top.1 > 0, "a line cut at the top: {top:?}");
    let viewport = editor.read_with(cx, |e, cx| e.viewport(cx));
    assert_eq!((viewport.top, viewport.scroll_off), (top.0 + 1, 2));
    cx.simulate_keystrokes("shift-h");
    let (_, after, rows) = view(cx);
    assert_eq!(after, top);
    assert!(rows.is_some_and(|rows| rows >= 2), "{rows:?}");
    cx.simulate_keystrokes("shift-l");
    let (_, after, rows) = view(cx);
    assert_eq!(after, top);
    assert!(rows.is_some_and(|rows| rows + 2 < visible), "{rows:?}");

    // A click on a line's second row is the char painted there.
    cx.simulate_keystrokes("G");
    let target = editor.read_with(cx, |e, _| e.buf.line_start(39) + cells + 3);
    let cell = editor
        .read_with(cx, |e, _| e.cell_origin(target))
        .expect("on screen");
    cx.simulate_click(point(cell.x + px(2.), cell.y + px(4.)), Modifiers::none());
    assert_eq!(editor.read_with(cx, |e, _| e.vim.cursor), target);

    // A tab of its own: this one does not wrap, another does.
    eval_in(&ws, "(set-buffer-option 'wrap false)", cx);
    cx.simulate_keystrokes("l h");
    assert_eq!(view(cx).0, None);
    cx.simulate_keystrokes(": e space b . t x t enter");
    cx.simulate_keystrokes("l h");
    let other = ws.read_with(cx, |ws, cx| {
        ws.active_editor().unwrap().read(cx).wrapped_view()
    });
    assert_eq!(other.0, Some(cells));
}

#[gpui::test]
fn folds_hide_lines_that_keys_and_the_view_go_over(cx: &mut TestAppContext) {
    // `a` is lines 0 to 21, `b` 22 to 24, then lines of one line each.
    let mut text = String::from("fn a() {\n");
    for n in 0..20 {
        text += &format!("    let x{n} = {n};\n");
    }
    text += "}\nfn b() {\n    1\n}\n";
    for n in 0..60 {
        text += &format!("const C{n}: u8 = {n};\n");
    }
    let project = Project::new(&[("a.rs", &text)]);
    let (ws, cx) = open(&project, &["a.rs"], cx);
    let editor = ws.read_with(cx, |ws, _| ws.active_editor().unwrap().clone());
    let folds = |cx: &mut VisualTestContext| editor.read_with(cx, |e, _| e.closed_folds());
    let line =
        |cx: &mut VisualTestContext| editor.read_with(cx, |e, _| e.buf.line_of(e.vim.cursor));
    let (_, visible) = editor.read_with(cx, |e, _| e.view());
    assert!(visible > 10, "{visible} rows");

    // `zc` on the function's first line folds it, and `j` goes over it.
    cx.simulate_keystrokes("g g z c");
    assert_eq!(folds(cx), [(0, 21)]);
    cx.simulate_keystrokes("j");
    assert_eq!(line(cx), 22);
    cx.simulate_keystrokes("k");
    assert_eq!(line(cx), 0);
    // On screen, the line after it is the next; a click there goes to it.
    assert_eq!(
        editor.read_with(cx, |e, _| e.visible_lines()),
        (0, 21 + visible - 1)
    );
    let origin = |offset: usize, cx: &mut VisualTestContext| {
        editor
            .read_with(cx, |e, _| e.cell_origin(offset))
            .expect("on screen")
    };
    let starts = editor.read_with(cx, |e, _| (e.buf.line_start(22), e.buf.line_start(23)));
    let (top, after, next) = (origin(0, cx), origin(starts.0, cx), origin(starts.1, cx));
    let row = next.y - after.y;
    assert_eq!(after.y - top.y, row);
    cx.simulate_click(point(after.x + px(2.), after.y + px(4.)), Modifiers::none());
    assert_eq!(line(cx), 22);

    // `zo` opens it; `za` from in it closes it, the cursor to its first
    // line, and opens it again.
    cx.simulate_keystrokes("g g z o");
    assert_eq!(folds(cx), []);
    cx.simulate_keystrokes("5 j z a");
    assert_eq!((folds(cx), line(cx)), (vec![(0, 21)], 0));
    cx.simulate_keystrokes("z a");
    assert_eq!(folds(cx), []);

    // A search that finds a place in a closed fold opens it.
    cx.simulate_keystrokes("z c / x 1 0 enter");
    assert_eq!((folds(cx), line(cx)), (vec![], 11));

    // `zM` closes them all, `zR` opens them all.
    cx.simulate_keystrokes("z shift-m");
    assert_eq!((folds(cx), line(cx)), (vec![(0, 21), (22, 24)], 0));
    cx.simulate_keystrokes("j j");
    assert_eq!(line(cx), 25);
    cx.simulate_keystrokes("2 k");
    assert_eq!(line(cx), 0);
    cx.simulate_keystrokes("z shift-r");
    assert_eq!(folds(cx), []);

    // A fold goes with the text as it is edited, and with undo.
    cx.simulate_keystrokes("z c shift-o / / escape");
    assert_eq!(folds(cx), [(1, 22)]);
    cx.simulate_keystrokes("u");
    assert_eq!(folds(cx), [(0, 21)]);

    // `dd` on a closed fold deletes all of it, and the fold with it.
    cx.simulate_keystrokes("g g d d");
    let after = editor.read_with(cx, |e, _| e.buf.text());
    assert!(after.starts_with("fn b() {\n"), "{after}");
    assert_eq!(folds(cx), []);
    cx.simulate_keystrokes("u z c");
    assert_eq!(folds(cx), [(0, 21)]);

    // Where lines wrap as well.
    assert_eq!(lisp("(set-option 'wrap true)", cx), "nil");
    cx.simulate_keystrokes("g g j");
    assert_eq!(line(cx), 22);
    assert_eq!(editor.read_with(cx, |e, _| e.visible_lines().0), 0);
    let (top, after) = (origin(0, cx), origin(starts.0, cx));
    assert_eq!(after.y - top.y, row);
}

#[gpui::test]
fn the_theme_option_picks_colors(cx: &mut TestAppContext) {
    use gpui::component::{ActiveTheme as _, Theme};
    let project = Project::new(&[("a.txt", "a\n")]);
    let (_ws, cx) = open(&project, &["a.txt"], cx);
    let examples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/themes");
    cx.update(|_, cx| crate::theme::load_dir(&examples, cx));
    // A color as `#rrggbb`.
    let hex = |color: gpui::Hsla| {
        let rgba = gpui::Rgba::from(color);
        let byte = |v: f32| (v * 255.).round() as u8;
        format!(
            "#{:02x}{:02x}{:02x}",
            byte(rgba.r),
            byte(rgba.g),
            byte(rgba.b)
        )
    };
    let colors = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let theme = cx.theme();
            let keyword = theme.highlight_theme.style("keyword").and_then(|s| s.color);
            (
                theme.mode.is_dark(),
                hex(theme.background),
                keyword.map(hex),
            )
        })
    };
    let system_is_dark = cx.update(|window, _| {
        matches!(
            window.appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        )
    });

    // One theme: its colors, the editor's and the syntax's, exactly.
    assert_eq!(lisp("(set-option 'theme \"Catppuccin Mocha\")", cx), "nil");
    let mocha = (true, "#1e1e2e".to_string(), Some("#cba6f7".to_string()));
    assert_eq!(colors(cx), mocha);
    // And it stays, whatever the system's appearance comes to.
    cx.update(|window, cx| crate::theme::apply(Some(window), cx));
    assert_eq!(colors(cx), mocha);

    // A light one and a dark one: as the system is.
    let pair = r#"(set-option 'theme '("Catppuccin Latte" "Catppuccin Mocha"))"#;
    assert_eq!(lisp(pair, cx), "nil");
    let latte = (false, "#eff1f5".to_string(), Some("#8839ef".to_string()));
    assert_eq!(
        colors(cx),
        if system_is_dark { mocha.clone() } else { latte }
    );

    // None: gpui-component's own, as the system is.
    assert_eq!(lisp("(set-option 'theme nil)", cx), "nil");
    let (dark, background, _) = colors(cx);
    assert_eq!(dark, system_is_dark);
    assert!(
        background != "#1e1e2e" && background != "#eff1f5",
        "{background}"
    );
    let name = cx.update(|_, cx| Theme::global(cx).theme_name().clone());
    assert!(name.starts_with("Default"), "{name}");

    // Names that are not there, or a pair the wrong way round.
    for (bad, said) in [
        (
            "(set-option 'theme \"Mocha\")",
            "there is no theme \"Mocha\" (Catppuccin Latte, Catppuccin Mocha",
        ),
        (
            r#"(set-option 'theme '("Catppuccin Mocha" "Catppuccin Latte"))"#,
            "is a dark theme, not a light one",
        ),
        (
            r#"(set-option 'theme '("Catppuccin Latte"))"#,
            "a light one's and a dark one's",
        ),
    ] {
        let error = cx.update(|_, cx| crate::script::eval(bad, cx)).unwrap_err();
        assert!(error.to_string().contains(said), "{bad}: {error}");
    }
    assert_eq!(colors(cx).1, background);
}

#[gpui::test]
fn the_editor_and_terminal_colors_go_by_the_theme(cx: &mut TestAppContext) {
    let theme = r##"{ "name": "Test", "themes": [{
        "name": "Test Dark", "mode": "dark",
        "colors": { "background": "#101010", "foreground": "#e0e0e0",
                    "warning.background": "#d0a000" },
        "med": { "search": "#00ff0080", "terminal-red": "#ff0000",
                 "git-added": "green", "no-such": "#ffffff" } }] }"##;
    let project = Project::new(&[("a.txt", "a\n"), ("themes/test.json", theme)]);
    let (_ws, cx) = open(&project, &["a.txt"], cx);
    cx.update(|_, cx| crate::theme::load_dir(&project.path("themes"), cx));
    let run = |source: &str, cx: &mut VisualTestContext| {
        let said = lisp(source, cx);
        cx.run_until_parked();
        said
    };
    // gpui-component takes the file for a theme, "med" and all.
    run(r#"(set-option 'theme "Test Dark")"#, cx);
    assert_eq!(run("(theme-color 'background)", cx), r##""#101010""##);

    // What the file does not say is as it was before there were names
    // for it: a shade of the text, the theme's warning seen through.
    assert_eq!(run("(theme-color 'color-column)", cx), r##""#e0e0e012""##);
    assert_eq!(
        run("(theme-color 'indent-guide-active)", cx),
        r##""#e0e0e059""##
    );
    assert_eq!(
        run("(theme-color 'git-added)", cx),
        run("(theme-color 'green)", cx)
    );
    let as_before = cx.update(|_, cx| {
        let theme = gpui::component::Theme::global(cx);
        let hex = |color| format!("\"{}\"", crate::theme::hex(color));
        (
            hex(theme.caret.opacity(0.7)),
            hex(theme.overlay.opacity(0.25)),
        )
    });
    assert_eq!(run("(theme-color 'cursor-inactive)", cx), as_before.0);
    assert_eq!(run("(theme-color 'popup-overlay)", cx), as_before.1);
    // And what it says goes over that.
    assert_eq!(run("(theme-color 'search)", cx), r##""#00ff0080""##);
    let palette = |cx: &mut VisualTestContext| cx.update(|_, cx| crate::terminal::palette(cx));
    let ansi = palette(cx).ansi;
    assert_eq!((ansi[1].r, ansi[1].g, ansi[1].b), (0xff, 0, 0));
    assert_eq!((ansi[2].r, ansi[2].g, ansi[2].b), (0x0d, 0xbc, 0x79));
    assert_eq!(palette(cx).background.r, 0x10);

    // Worked out from the theme's colors after a program's: a warning of
    // its own moves the flash's.
    run(r##"(set-theme-color 'warning "#0000ff")"##, cx);
    assert!(run("(theme-color 'flash-target)", cx).starts_with(r##""#0000ff"##));
    // A program's goes over the file's, and nil gives the file's back.
    run(r##"(set-theme-color 'search "#123456")"##, cx);
    assert_eq!(run("(theme-color 'search)", cx), r##""#123456""##);
    run("(set-theme-color 'search nil)", cx);
    assert_eq!(run("(theme-color 'search)", cx), r##""#00ff0080""##);
    // One of med's can be another of them, and is drawn by its name.
    run("(set-theme-color 'git-modified 'terminal-red)", cx);
    assert_eq!(run("(theme-color 'git-modified)", cx), r##""#ff0000""##);
    let named = crate::panel::color("bg", &med_lisp::Value::symbol("git-modified")).ok();
    let drawn = cx.update(|_, cx| crate::theme::hex(named.unwrap().of(cx)));
    assert_eq!(drawn, "#ff0000");
}

#[gpui::test]
fn programs_read_and_change_the_theme_colors(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let examples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/themes");
    cx.update(|_, cx| crate::theme::load_dir(&examples, cx));
    let run = |source: &str, cx: &mut VisualTestContext| {
        let said = lisp(source, cx);
        cx.run_until_parked();
        said
    };
    run(r#"(set-option 'theme "Catppuccin Mocha")"#, cx);

    // By name, as a layout's colors are written, and back into one.
    assert_eq!(run("(theme-color 'red)", cx), r##""#f38ba8""##);
    assert_eq!(run("(theme-color :cyan-light)", cx), r##""#89dceb""##);
    assert_eq!(run("(theme-color 'selection)", cx), r##""#9399b24d""##);
    let hex = |color: Option<crate::panel::Color>, cx: &mut VisualTestContext| {
        cx.update(|_, cx| crate::theme::hex(color.unwrap().of(cx)))
    };
    let selection = run("(theme-color 'selection)", cx);
    let parsed =
        crate::panel::color("bg", &med_lisp::Value::from(selection.trim_matches('"'))).ok();
    assert_eq!(hex(parsed, cx), "#9399b24d");
    let red = crate::panel::color("bg", &med_lisp::Value::symbol("red")).ok();
    assert_eq!(hex(red, cx), "#f38ba8");
    assert!(
        eval_in(&ws, "(theme-color 'crimson)", cx)
            .starts_with("1:1: theme-color: crimson is not a color of the theme (accent ")
    );

    // Told once of each theme that brings other colors, and not of one
    // that brings the same, nor of a program's own colors.
    run("(def told nil)", cx);
    run(
        "(add-hook 'theme-changed (fn (name) (set! told (cons name told)) (set-theme-color 'accent 'red)))",
        cx,
    );
    run(r#"(set-option 'theme "Catppuccin Latte")"#, cx);
    assert_eq!(run("told", cx), r#"("Catppuccin Latte")"#);
    assert_eq!(run("(theme-color 'accent)", cx), r##""#d20f39""##);
    run(r#"(set-option 'theme "Catppuccin Latte")"#, cx);
    run("(set-option 'ui-font-size 18)", cx);
    assert_eq!(run("(length told)", cx), "1");

    // A program's color stays over the next theme, the size of the rest
    // put on again, and a color of the theme is the new theme's.
    run(r##"(set-theme-color 'sidebar "#123456")"##, cx);
    run(r#"(set-option 'theme "Catppuccin Mocha")"#, cx);
    assert_eq!(
        run("told", cx),
        r#"("Catppuccin Mocha" "Catppuccin Latte")"#
    );
    assert_eq!(run("(theme-color 'sidebar)", cx), r##""#123456""##);
    assert_eq!(run("(theme-color 'accent)", cx), r##""#f38ba8""##);
    run("(set-option 'ui-font-size nil)", cx);
    assert_eq!(run("(theme-color 'sidebar)", cx), r##""#123456""##);

    // nil gives the theme's own back, and so does running the init file
    // again, which also puts back the theme there was before any program
    // chose one, and forgets the hook that would color the next.
    run("(set-theme-color 'sidebar nil)", cx);
    assert_ne!(run("(theme-color 'sidebar)", cx), r##""#123456""##);
    assert_eq!(run("(theme-color 'accent)", cx), r##""#f38ba8""##);
    cx.update(|_, cx| crate::script::run_init(&project.path("nope.mlisp"), cx));
    let theme = cx.update(|_, cx| cx.global::<crate::Settings>().theme.clone());
    assert_eq!(theme, crate::theme::ThemeChoice::System);
    run(r#"(set-option 'theme "Catppuccin Mocha")"#, cx);
    assert_eq!(run("(theme-color 'accent)", cx), r##""#313244""##);
    assert!(
        eval_in(&ws, r#"(set-theme-color 'accent "crimson")"#, cx)
            .starts_with("1:1: set-theme-color: crimson is not a color of the theme")
    );
}

/// A completion written as a snippet goes in as its text, with the
/// cursor at the first place to fill in.
#[gpui::test]
fn a_snippet_goes_in_as_its_text(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "x = ad\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let editor = ws.read_with(cx, |ws, _| ws.active_editor().unwrap().clone());
    cx.simulate_keystrokes("A");
    editor.update(cx, |e, _| {
        e.show_completions(vec![lsp_types::CompletionItem {
            label: "add".into(),
            insert_text: Some("add(${1:a}, ${2:b})$0".into()),
            insert_text_format: Some(lsp_types::InsertTextFormat::SNIPPET),
            ..Default::default()
        }])
    });
    cx.simulate_keystrokes("tab");
    assert_eq!(text(&ws, cx), "x = add(a, b)\n");
    assert_eq!(editor.read_with(cx, |e, _| e.vim.cursor), "x = add(".len());
}

/// A row of the completion menu says what the server adds to the label
/// right after it, and to the side what the server says there of the
/// item, or else what the item says it is.
#[test]
fn a_completion_is_shown_with_what_its_server_adds() {
    use crate::editor::completion_notes;
    let mut item = lsp_types::CompletionItem {
        label: "Variant1".into(),
        detail: Some("Bar".into()),
        ..Default::default()
    };
    assert_eq!(completion_notes(&item), ("", "Bar"));
    item.label_details = Some(lsp_types::CompletionItemLabelDetails {
        detail: Some("(use crate::foo::Bar::Variant1)".into()),
        description: None,
    });
    assert_eq!(
        completion_notes(&item),
        ("(use crate::foo::Bar::Variant1)", "Bar")
    );
    item.label_details.as_mut().unwrap().description = Some("Variant1".into());
    assert_eq!(completion_notes(&item).1, "Variant1");
}

/// An edit a language server sends: `text` put in at a place.
fn insertion(line: u32, character: u32, text: &str) -> lsp_types::TextEdit {
    let at = lsp_types::Position::new(line, character);
    lsp_types::TextEdit {
        range: lsp_types::Range::new(at, at),
        new_text: text.into(),
    }
}

/// What its server says goes with a completion, once asked, is put in
/// when the answer comes: only what is before the completion, with the
/// cursor and the places of its snippet moving as the text does.
#[gpui::test]
fn what_goes_with_a_completion_is_put_in_after_it(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "x = ad\n")]);
    let (ws, editor, cx) = accept_snippet(&project, "add", "add(${1:a}, ${2:b})$0", cx);
    assert_eq!(text(&ws, cx), "x = add(a, b)\n");
    editor.update(cx, |e, cx| {
        let edits = [insertion(0, 0, "use m::add;\n"), insertion(0, 13, ";")];
        e.finish_completion(&edits, cx);
    });
    assert_eq!(text(&ws, cx), "use m::add;\nx = add(a, b)\n");
    assert_eq!(
        editor.read_with(cx, |e, _| e.vim.cursor),
        "use m::add;\nx = add(".len()
    );
    cx.simulate_input("first");
    cx.simulate_keystrokes("tab");
    cx.simulate_input("second");
    assert_eq!(text(&ws, cx), "use m::add;\nx = add(first, second)\n");
    // It is said once: an answer that comes again changes nothing.
    editor.update(cx, |e, cx| {
        e.finish_completion(&[insertion(0, 0, "use m::add;\n")], cx)
    });
    assert_eq!(text(&ws, cx), "use m::add;\nx = add(first, second)\n");
    // It is undone with the completion it goes with.
    cx.simulate_keystrokes("escape u");
    assert_eq!(text(&ws, cx), "x = ad\n");
}

/// What goes with a completion is for the text as it was: an answer that
/// comes after the completion was undone, or after the text before it
/// changed, is let go.
#[gpui::test]
fn what_goes_with_a_completion_is_not_put_in_other_text(cx: &mut TestAppContext) {
    let import = [insertion(0, 0, "use m::add;\n")];
    let project = Project::new(&[("a.txt", "x = ad\n")]);
    let (ws, editor, cx) = accept_snippet(&project, "add", "add(${1:a}, ${2:b})$0", cx);
    cx.simulate_keystrokes("escape u");
    assert_eq!(text(&ws, cx), "x = ad\n");
    editor.update(cx, |e, cx| e.finish_completion(&import, cx));
    assert_eq!(text(&ws, cx), "x = ad\n");

    cx.simulate_keystrokes("A");
    editor.update(cx, |e, _| {
        e.show_completions(vec![lsp_types::CompletionItem {
            label: "add".into(),
            ..Default::default()
        }])
    });
    cx.simulate_keystrokes("tab");
    assert_eq!(text(&ws, cx), "x = add\n");
    // The completion is where it was, but not what is before it.
    editor.update(cx, |e, cx| {
        let mut renamed = insertion(0, 0, "y");
        renamed.range.end.character = 1;
        e.apply_text_edits(&[renamed], cx);
        e.finish_completion(&import, cx);
    });
    assert_eq!(text(&ws, cx), "y = add\n");
}

/// The tokens a language server tells apart are drawn where it says, a
/// change sent as only what changed; an edit takes away those it
/// touches and moves those after it.
#[gpui::test]
fn semantic_tokens_follow_the_text(cx: &mut TestAppContext) {
    use crate::lsp::{SemanticAnswer, SemanticTokens};
    let project = Project::new(&[("a.txt", "let point = Point::new();\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let editor = ws.read_with(cx, |ws, _| ws.active_editor().unwrap().clone());
    let legend = std::sync::Arc::new(lsp_types::SemanticTokensLegend {
        token_types: vec![
            lsp_types::SemanticTokenType::VARIABLE,
            lsp_types::SemanticTokenType::STRUCT,
            lsp_types::SemanticTokenType::FUNCTION,
        ],
        token_modifiers: Vec::new(),
    });
    let answer = |tokens| SemanticAnswer {
        server: "ra".into(),
        legend: legend.clone(),
        tokens,
    };
    let texts = |cx: &mut VisualTestContext| editor.read_with(cx, |e, _| e.semantic_token_texts());
    editor.update(cx, |e, _| {
        let version = e.buf.version();
        let all = SemanticTokens::All {
            result_id: Some("1".into()),
            data: vec![0, 4, 5, 0, 0, 0, 8, 5, 1, 0, 0, 7, 3, 2, 0],
        };
        assert!(e.take_tokens(version, answer(all)));
    });
    assert_eq!(
        texts(cx),
        [
            ("point".to_string(), "variable"),
            ("Point".to_string(), "type"),
            ("new".to_string(), "function"),
        ]
    );

    // Only what changed: one number of the last token taken away, which
    // leaves it short of its five, so it goes.
    editor.update(cx, |e, _| {
        let version = e.buf.version();
        let changes = SemanticTokens::Changes {
            result_id: Some("2".into()),
            edits: vec![lsp_types::SemanticTokensEdit {
                start: 13,
                delete_count: 1,
                data: None,
            }],
        };
        assert!(e.take_tokens(version, answer(changes)));
    });
    assert_eq!(texts(cx).len(), 2);

    // `let` becomes `const`: nothing is touched but the tokens move.
    cx.simulate_keystrokes("c w");
    cx.simulate_input("const");
    cx.simulate_keystrokes("escape");
    assert_eq!(
        texts(cx),
        [
            ("point".to_string(), "variable"),
            ("Point".to_string(), "type"),
        ]
    );
    // Changing a name takes its token away.
    cx.simulate_keystrokes("w x");
    assert_eq!(texts(cx), [("Point".to_string(), "type")]);
}

/// Open the completion menu on `line` with one snippet, and accept it.
fn accept_snippet<'a>(
    project: &Project,
    label: &str,
    snippet: &str,
    cx: &'a mut TestAppContext,
) -> (
    Entity<Workspace>,
    Entity<crate::editor::Editor>,
    &'a mut VisualTestContext,
) {
    let (ws, cx) = open(project, &["a.txt"], cx);
    let editor = ws.read_with(cx, |ws, _| ws.active_editor().unwrap().clone());
    cx.simulate_keystrokes("A");
    editor.update(cx, |e, _| {
        e.show_completions(vec![lsp_types::CompletionItem {
            label: label.into(),
            insert_text: Some(snippet.into()),
            insert_text_format: Some(lsp_types::InsertTextFormat::SNIPPET),
            ..Default::default()
        }])
    });
    cx.simulate_keystrokes("tab");
    (ws, editor, cx)
}

/// `Tab` goes from place to place of a snippet, and `S-Tab` back; what is
/// typed at a placeholder takes its place; at the last place the snippet
/// is done with, and `Tab` is a tab again.
#[gpui::test]
fn tab_goes_through_the_places_of_a_snippet(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "x = ad\n")]);
    let (ws, editor, cx) = accept_snippet(&project, "add", "add(${1:a}, ${2:b})$0", cx);
    let at = |cx: &mut VisualTestContext| editor.read_with(cx, |e, _| e.vim.cursor);
    let current = |cx: &mut VisualTestContext| {
        editor.read_with(cx, |e, _| e.snippet_places().map(|(current, _)| current))
    };
    assert_eq!(text(&ws, cx), "x = add(a, b)\n");
    assert_eq!((at(cx), current(cx)), (8, Some(0)));
    cx.simulate_input("first");
    assert_eq!(text(&ws, cx), "x = add(first, b)\n");
    cx.simulate_keystrokes("tab");
    assert_eq!((at(cx), current(cx)), (15, Some(1)));
    cx.simulate_keystrokes("shift-tab");
    assert_eq!((at(cx), current(cx)), (8, Some(0)));
    // Back at a place typed in, it is fresh again: typing replaces it.
    cx.simulate_input("1");
    assert_eq!(text(&ws, cx), "x = add(1, b)\n");
    cx.simulate_keystrokes("tab");
    // A backspace on a placeholder takes it away, and only it.
    cx.simulate_keystrokes("backspace");
    assert_eq!(text(&ws, cx), "x = add(1, )\n");
    cx.simulate_input("2");
    cx.simulate_keystrokes("tab");
    assert_eq!(text(&ws, cx), "x = add(1, 2)\n");
    assert_eq!((at(cx), current(cx)), (13, None));
    // Done with, `Tab` indents again.
    cx.simulate_keystrokes("tab");
    assert!(at(cx) > 13);
    assert_eq!(text(&ws, cx).trim_end(), "x = add(1, 2)");
    // The insert, snippet and all, is one change to undo.
    cx.simulate_keystrokes("escape u");
    assert_eq!(text(&ws, cx), "x = ad\n");
}

/// A place written more than once: what is typed in one is in all.
#[gpui::test]
fn the_ranges_of_a_place_follow_the_one_typed_in(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "\n")]);
    let (ws, editor, cx) = accept_snippet(&project, "let", "let ${1:name} = 1; f($1, $1)$0", cx);
    assert_eq!(text(&ws, cx), "let name = 1; f(name, name)\n");
    assert_eq!(editor.read_with(cx, |e, _| e.vim.cursor), 4);
    cx.simulate_input("count");
    assert_eq!(text(&ws, cx), "let count = 1; f(count, count)\n");
    cx.simulate_keystrokes("backspace backspace");
    assert_eq!(text(&ws, cx), "let cou = 1; f(cou, cou)\n");
    cx.simulate_keystrokes("tab");
    assert_eq!(
        editor.read_with(cx, |e, _| e.vim.cursor),
        "let cou = 1; f(cou, cou)".len()
    );
}

/// Leaving insert mode, or the snippet, is done with it.
#[gpui::test]
fn leaving_a_snippet_is_done_with_it(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "\n")]);
    let (ws, editor, cx) = accept_snippet(&project, "f", "f(${1:a}, ${2:b})", cx);
    let filling =
        |cx: &mut VisualTestContext| editor.read_with(cx, |e, _| e.snippet_places().is_some());
    assert!(filling(cx));
    cx.simulate_keystrokes("escape");
    assert!(!filling(cx));
    // `Tab` in insert mode indents once more.
    cx.simulate_keystrokes("A tab");
    assert!(text(&ws, cx).starts_with("f(a, b) "));
}

/// The places of the name under the cursor stay while the cursor is on
/// one of them, and go when it leaves them or the text changes.
#[gpui::test]
fn the_places_of_a_name_go_when_the_cursor_leaves(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "let a = 1;\na + a\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let editor = ws.read_with(cx, |ws, _| ws.active_editor().unwrap().clone());
    let at = |line: u32, character: u32| lsp_types::Position { line, character };
    let place = |line, from, to, kind| lsp_types::DocumentHighlight {
        range: lsp_types::Range::new(at(line, from), at(line, to)),
        kind: Some(kind),
    };
    let found = [
        place(0, 4, 5, lsp_types::DocumentHighlightKind::WRITE),
        place(1, 0, 1, lsp_types::DocumentHighlightKind::READ),
        place(1, 4, 5, lsp_types::DocumentHighlightKind::READ),
    ];
    let marked =
        |cx: &mut VisualTestContext| editor.read_with(cx, |e, _| e.document_highlights().to_vec());
    // On `a`, where it is let.
    cx.simulate_keystrokes("w");
    editor.update(cx, |e, cx| {
        e.request_highlights(cx);
        let key = (e.buf.version(), e.vim.cursor);
        // An answer for another place of the cursor is no answer.
        assert!(!e.apply_document_highlights((key.0, key.1 + 1), &found));
        assert!(e.apply_document_highlights(key, &found));
    });
    assert_eq!(marked(cx), [(4..5, true), (11..12, false), (15..16, false)]);

    // To another `a`: they stay.
    cx.simulate_keystrokes("j 0");
    editor.update(cx, |e, cx| e.request_highlights(cx));
    assert_eq!(marked(cx).len(), 3);
    // Off it: they go.
    cx.simulate_keystrokes("l");
    editor.update(cx, |e, cx| e.request_highlights(cx));
    assert!(marked(cx).is_empty());

    // An edit takes them away too.
    cx.simulate_keystrokes("h");
    editor.update(cx, |e, cx| {
        e.request_highlights(cx);
        let key = (e.buf.version(), e.vim.cursor);
        assert!(e.apply_document_highlights(key, &found));
    });
    cx.simulate_keystrokes("x");
    editor.update(cx, |e, cx| e.request_highlights(cx));
    assert!(marked(cx).is_empty());
}

#[gpui::test]
fn lenses_stand_after_the_line(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\ntwo\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let editor = ws.read_with(cx, |ws, _| ws.active_editor().unwrap().clone());
    let lens = |line: u32, title: &str| lsp_types::CodeLens {
        range: lsp_types::Range::new(
            lsp_types::Position::new(line, 0),
            lsp_types::Position::new(line, 1),
        ),
        command: Some(lsp_types::Command {
            title: title.to_string(),
            command: "run".to_string(),
            arguments: None,
        }),
        data: None,
    };
    // Those of a line together; one with nothing to call it, or past
    // the end of the text, is left out.
    let lenses = [
        lens(0, "Run"),
        lens(0, " Debug "),
        lens(1, " "),
        lens(9, "Far"),
    ];
    editor.update(cx, |e, _| e.set_lenses(lenses.iter()));
    let texts = |cx: &mut VisualTestContext| editor.read_with(cx, |e, _| e.lens_texts());
    let after = |line: usize, cx: &mut VisualTestContext| {
        editor.read_with(cx, |e, _| e.lens_after(line).map(str::to_string))
    };
    assert_eq!(texts(cx), [(0, "Run | Debug".to_string())]);
    let redraw = |cx: &mut VisualTestContext| {
        cx.simulate_keystrokes("l h");
        cx.run_until_parked();
    };

    // Drawn only when the option is on, and not where lines wrap.
    redraw(cx);
    assert_eq!(after(0, cx), None);
    assert_eq!(lisp("(set-option 'code-lens true)", cx), "nil");
    redraw(cx);
    assert_eq!(after(0, cx).as_deref(), Some("    Run | Debug"));
    assert_eq!(after(1, cx), None);
    eval_in(&ws, "(set-buffer-option 'wrap true)", cx);
    redraw(cx);
    assert_eq!(after(0, cx), None);
    eval_in(&ws, "(reset-buffer-option 'wrap)", cx);
    eval_in(&ws, "(set-buffer-option 'code-lens false)", cx);
    redraw(cx);
    assert_eq!(after(0, cx), None);
    eval_in(&ws, "(reset-buffer-option 'code-lens)", cx);

    // They go with their line as the text above it changes.
    cx.simulate_keystrokes("shift-o x escape");
    cx.run_until_parked();
    redraw(cx);
    assert_eq!(texts(cx), [(1, "Run | Debug".to_string())]);
    assert_eq!(after(1, cx).as_deref(), Some("    Run | Debug"));
    assert_eq!(lisp("(set-option 'code-lens false)", cx), "nil");
}

#[gpui::test]
fn inlay_hints_stand_in_the_line(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "let x = 1;\na\tb\n"), ("b.txt", "b\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let editor = ws.read_with(cx, |ws, _| ws.active_editor().unwrap().clone());
    // `: i32` after `x`, `XY` before the tab of the second line.
    let tab_line = editor.read_with(cx, |e, _| e.buf.line_start(1));
    editor.update(cx, |e, _| {
        e.set_inlay_hints(&[(5, ": i32"), (tab_line + 1, "XY")])
    });
    let x = |offset: usize, cx: &mut VisualTestContext| {
        let origin: f32 = editor.read_with(cx, |e, _| {
            let line = e.buf.line_start(e.buf.line_of(offset));
            (e.cell_origin(offset).unwrap().x - e.cell_origin(line).unwrap().x).into()
        });
        let cell: f32 = editor.read_with(cx, |e, _| {
            (e.cell_origin(1).unwrap().x - e.cell_origin(0).unwrap().x).into()
        });
        (origin / cell).round() as usize
    };
    let redraw = |cx: &mut VisualTestContext| cx.simulate_keystrokes("l h");

    // Off, as at first: not there.
    redraw(cx);
    assert_eq!(x(6, cx), 6);

    // On: the `=` after the hint is 5 cells further, on screen and to a
    // click; a tab stops where it would without the hint, and what is
    // after it is the hint's 2 cells further.
    assert_eq!(lisp("(set-option 'inlay-hints true)", cx), "nil");
    redraw(cx);
    assert_eq!(x(6, cx), 11);
    assert_eq!(x(tab_line + 2, cx), 6);
    let cell = editor.read_with(cx, |e, _| e.cell_origin(6)).unwrap();
    cx.simulate_click(point(cell.x + px(2.), cell.y + px(4.)), Modifiers::none());
    assert_eq!(editor.read_with(cx, |e, _| e.vim.cursor), 6);

    // A tab of its own, and none where lines wrap.
    eval_in(&ws, "(set-buffer-option 'inlay-hints false)", cx);
    redraw(cx);
    assert_eq!(x(6, cx), 6);
    eval_in(&ws, "(reset-buffer-option 'inlay-hints)", cx);
    eval_in(&ws, "(set-buffer-option 'wrap true)", cx);
    redraw(cx);
    assert_eq!(x(6, cx), 6);
    eval_in(&ws, "(reset-buffer-option 'wrap)", cx);
    redraw(cx);
    assert_eq!(x(6, cx), 11);

    // Hints go with the text as it is edited, and an answer for the text
    // as it was before an edit is not taken.
    let version = editor.read_with(cx, |e, _| e.buf.version());
    cx.simulate_keystrokes("g g I l e t space escape");
    assert_eq!(text(&ws, cx), "let let x = 1;\na\tb\n");
    assert_eq!(x(10, cx), 15);
    let stale = lsp_types::InlayHint {
        position: lsp_types::Position::new(0, 1),
        label: lsp_types::InlayHintLabel::String("stale".into()),
        kind: None,
        text_edits: None,
        tooltip: None,
        padding_left: None,
        padding_right: None,
        data: None,
    };
    let taken = editor.update(cx, |e, _| {
        e.apply_inlay_hints(version, std::slice::from_ref(&stale))
    });
    assert!(!taken);
    assert_eq!(
        editor.read_with(cx, |e, _| e.inlay_hint_texts()),
        [": i32", "XY"]
    );
    let now = editor.read_with(cx, |e, _| e.buf.version());
    let taken = editor.update(cx, |e, _| e.apply_inlay_hints(now, &[stale]));
    assert!(taken);
    assert_eq!(editor.read_with(cx, |e, _| e.inlay_hint_texts()), ["stale"]);
}

#[gpui::test]
fn the_indent_guides_option(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n"), ("b.txt", "b\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let on = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            ws.active_editor().unwrap().read(cx).indent_guides(cx)
        })
    };
    assert!(!on(&ws, cx));
    assert_eq!(lisp("(set-option 'indent-guides true)", cx), "nil");
    assert!(on(&ws, cx));
    eval_in(&ws, "(set-buffer-option 'indent-guides false)", cx);
    assert!(!on(&ws, cx));
    cx.simulate_keystrokes(": e space b . t x t enter");
    assert!(on(&ws, cx));
}

#[gpui::test]
fn the_whitespace_option(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "\ta b\n"), ("b.txt", "b\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let on = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            ws.active_editor().unwrap().read(cx).whitespace(cx)
        })
    };
    assert!(!on(&ws, cx));
    assert_eq!(lisp("(set-option 'whitespace true)", cx), "nil");
    assert!(on(&ws, cx));
    eval_in(&ws, "(set-buffer-option 'whitespace false)", cx);
    assert!(!on(&ws, cx));
    eval_in(&ws, "(reset-buffer-option 'whitespace)", cx);
    assert!(on(&ws, cx));
    eval_in(&ws, "(set-buffer-option 'whitespace false)", cx);
    cx.simulate_keystrokes(": e space b . t x t enter");
    assert!(on(&ws, cx));
}

#[test]
fn sticky_scroll_gives_each_row_the_next_scope_in() {
    use crate::editor::sticky_scopes;
    //   0 mod m {
    //   1     fn f() {
    //   2         a();
    //   3         b();
    //   4     }
    //   5     fn g() {
    //   6         c();
    //   7     }
    //   8 }
    let (m, f, g) = ((0, 8), (1, 4), (5, 7));
    let scopes = |line: usize| match line {
        1 | 5 | 8 => vec![m],
        2..=4 => vec![m, f],
        6 | 7 => vec![m, g],
        _ => vec![],
    };
    // The view from `top` on, a line to a row.
    let view = |top: usize| move |row: usize| Some((top + row, top + row)).filter(|l| l.0 < 9);
    let far = 100;
    assert_eq!(sticky_scopes(5, far, view(0), scopes), []);
    // `f`'s first line, gone under `m`'s, stands in the row after it.
    assert_eq!(sticky_scopes(5, far, view(1), scopes), [m, f]);
    assert_eq!(sticky_scopes(5, far, view(2), scopes), [m, f]);
    // `f`'s stands over its last line too; then under the second row
    // `f` has ended and `g` not begun: `m` alone.
    assert_eq!(sticky_scopes(5, far, view(3), scopes), [m, f]);
    assert_eq!(sticky_scopes(5, far, view(4), scopes), [m]);
    assert_eq!(sticky_scopes(5, far, view(6), scopes), [m, g]);
    assert_eq!(sticky_scopes(5, far, view(9), scopes), []);
    // No more than so many.
    assert_eq!(sticky_scopes(1, far, view(2), scopes), [m]);
    // Never over the cursor's line, though part of a row be over it.
    assert_eq!(sticky_scopes(5, 3, view(2), scopes), [m]);
    assert_eq!(sticky_scopes(5, 2, view(2), scopes), []);
    let part = |row: usize| Some((2 + row, 3 + row));
    assert_eq!(sticky_scopes(5, 4, part, scopes), [m]);
}

#[gpui::test]
fn sticky_scroll_shows_where_the_view_is(cx: &mut TestAppContext) {
    use gpui::{ScrollDelta, ScrollEvent};
    let mut text = String::from("fn first() {}\nmod m {\nimpl X {\n    fn f() {\n");
    for n in 0..60 {
        text += &format!("        let x{n} = {n};\n");
    }
    text += "    }\n}\n}\n";
    let project = Project::new(&[("a.rs", &text)]);
    let (ws, cx) = open(&project, &["a.rs"], cx);
    let editor = ws.read_with(cx, |ws, _| ws.active_editor().unwrap().clone());
    let sticky = |cx: &mut VisualTestContext| editor.read_with(cx, |e, _| e.sticky_lines());
    let lines = |cx: &mut VisualTestContext| -> Vec<usize> {
        sticky(cx).into_iter().map(|(line, _)| line).collect()
    };
    let (_, visible) = editor.read_with(cx, |e, _| e.view());
    assert!(visible >= 12, "{visible} rows");

    // Off, nothing stands at the top.
    cx.simulate_keystrokes("4 0 G z z l h");
    assert_eq!(lines(cx), Vec::<usize>::new());

    // On: the module, the impl and the function the view is down in.
    assert_eq!(lisp("(set-option 'sticky-scroll true)", cx), "nil");
    cx.simulate_keystrokes("l h");
    assert_eq!(lines(cx), [1, 2, 3]);

    // A click on the function's goes to it, where it stood; but for the
    // scroll-off, which is kept as ever.
    assert_eq!(lisp("(set-option 'scroll-off 0)", cx), "nil");
    let (_, bounds) = sticky(cx)[2];
    cx.simulate_click(bounds.center(), Modifiers::none());
    let at = editor.read_with(cx, |e, _| e.buf.line_start(3) + 4);
    assert_eq!(editor.read_with(cx, |e, _| e.vim.cursor), at);
    assert_eq!(editor.read_with(cx, |e, _| e.visible_lines().0), 1);
    // Its lines are in sight now: none stands over them.
    cx.simulate_keystrokes("l h");
    assert_eq!(lines(cx), Vec::<usize>::new());

    // As the line after a scope comes up, its line is pushed up under the
    // one before: `f` ends with line 64, here under the third row.
    cx.simulate_keystrokes("6 3 G z t 4 j");
    assert_eq!(lines(cx), [1, 2, 3]);
    let row = sticky(cx)[2].1;
    let height = row.size.height;
    cx.simulate_event(ScrollEvent {
        position: point(row.center().x, row.top() + height * 6.),
        delta: ScrollDelta::Pixels(point(px(0.), -height / 2.)),
        ..Default::default()
    });
    cx.run_until_parked();
    let pushed = sticky(cx)[2].1;
    assert_eq!(pushed.top(), row.top() - height / 2.);

    // Where lines wrap as well.
    assert_eq!(lisp("(set-option 'wrap true)", cx), "nil");
    cx.simulate_keystrokes("4 0 G z z l h");
    assert_eq!(lines(cx), [1, 2, 3]);
    let (_, bounds) = sticky(cx)[2];
    cx.simulate_click(bounds.center(), Modifiers::none());
    assert_eq!(editor.read_with(cx, |e, _| e.vim.cursor), at);
    assert_eq!(editor.read_with(cx, |e, _| e.visible_lines().0), 1);

    // A tab can have its own.
    eval_in(&ws, "(set-buffer-option 'sticky-scroll false)", cx);
    cx.simulate_keystrokes("4 0 G z z l h");
    assert_eq!(lines(cx), Vec::<usize>::new());
}

#[gpui::test]
fn the_wheel_scrolls_no_further_right_than_the_text(cx: &mut TestAppContext) {
    use gpui::{ScrollDelta, ScrollEvent};
    let long = "x".repeat(300);
    let mut text = format!("{long}\n");
    for _ in 0..100 {
        text += "short\n";
    }
    let project = Project::new(&[("a.txt", &text)]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let editor = ws.read_with(cx, |ws, _| ws.active_editor().unwrap().clone());
    let scrolled = |cx: &mut VisualTestContext| editor.read_with(cx, |e, _| e.scroll_left_cells());
    let (_, visible) = editor.read_with(cx, |e, _| e.view());
    let wheel = |x: f32, y: f32, cx: &mut VisualTestContext| {
        cx.simulate_event(ScrollEvent {
            position: point(px(200.), px(100.)),
            delta: ScrollDelta::Pixels(point(px(x), px(y))),
            ..Default::default()
        });
        cx.run_until_parked();
    };

    // Far to the right: the long line's end, and a few cells after it, but
    // no further.
    for _ in 0..50 {
        wheel(-1000., 0., cx);
    }
    let most = scrolled(cx);
    assert!(most > 0., "{most}");
    assert!(most <= 300. + 4., "{most}");
    wheel(-1000., 0., cx);
    assert_eq!(scrolled(cx), most);

    // Down to where the lines are short, the view comes back to them.
    wheel(0., -2000., cx);
    assert!(editor.read_with(cx, |e, _| e.view().0) > visible);
    assert_eq!(scrolled(cx), 0.);
    wheel(-1000., 0., cx);
    assert_eq!(scrolled(cx), 0.);
}

#[gpui::test]
fn the_wheel_scrolls_right_to_a_diagnostics_end(cx: &mut TestAppContext) {
    use gpui::{ScrollDelta, ScrollEvent};
    let mut text = format!("{}\n", "y".repeat(100));
    for _ in 0..100 {
        text += "short\n";
    }
    let project = Project::new(&[("a.rs", &text)]);
    let (ws, cx) = open(&project, &["a.rs"], cx);
    let editor = ws.read_with(cx, |ws, _| ws.active_editor().unwrap().clone());
    let scrolled = |cx: &mut VisualTestContext| editor.read_with(cx, |e, _| e.scroll_left_cells());
    let wheel = |x: f32, y: f32, cx: &mut VisualTestContext| {
        cx.simulate_event(ScrollEvent {
            position: point(px(200.), px(100.)),
            delta: ScrollDelta::Pixels(point(px(x), px(y))),
            ..Default::default()
        });
        cx.run_until_parked();
    };
    // The lines all fit in the view: no way to the right.
    wheel(-1000., 0., cx);
    assert_eq!(scrolled(cx), 0.);

    // A server says so much of the first line that what is drawn after
    // its end, 160 cells of it, does not fit: it can be scrolled to.
    let at = lsp_types::Position::new(0, 0);
    let diagnostic = lsp_types::Diagnostic {
        range: lsp_types::Range::new(at, at),
        message: "x".repeat(300),
        ..Default::default()
    };
    let store = ws.read_with(cx, |ws, _| ws.lsp());
    let path = project.path("a.rs");
    store.update(cx, |store, cx| {
        store.say_diagnostics(&path, vec![diagnostic], cx)
    });
    cx.run_until_parked();
    assert_eq!(editor.read_with(cx, |e, _| e.diagnostics().len()), 1);
    for _ in 0..50 {
        wheel(-1000., 0., cx);
    }
    let most = scrolled(cx);
    assert!(most > 0., "{most}");
    // The line, the gap of 3 cells, the message and the margin of 4.
    assert!(most <= (100 + 3 + 160 + 4) as f32, "{most}");
    wheel(-1000., 0., cx);
    assert_eq!(scrolled(cx), most);
}

#[gpui::test]
fn scripts_define_commands(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n"), ("b.txt", "b\n"), ("c.txt", "c\n")]);
    let (ws, cx) = open(&project, &["a.txt", "b.txt", "c.txt"], cx);
    let message = |cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, _| ws.message.clone().unwrap_or_default())
    };
    // Type a command line as a user would, and read the status bar. The
    // line is one line: what is broken up below for reading is joined.
    let ex = |line: &str, cx: &mut VisualTestContext| {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        cx.simulate_keystrokes(":");
        cx.simulate_input(&line);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        ws.read_with(cx, |ws, _| ws.message.clone().unwrap_or_default())
    };
    let path = |name: &str| project.path(name).display().to_string();

    // A command made of other commands...
    assert_eq!(
        ex(
            r#"eval (defcommand "user.skip" "Go two tabs on"
                 (fn () (run "workspace.next_tab") (run "bn")))"#,
            cx
        ),
        "\"user.skip\""
    );
    // ...runs from the command line by its name...
    ex("user.skip", cx);
    assert_eq!(active_file(&ws, cx), Some(project.path("c.txt")));
    // ...and from a key, like any other.
    ex(r#"eval (bind 'normal "<Space>j" "user.skip")"#, cx);
    cx.simulate_keystrokes("space j");
    cx.run_until_parked();
    assert_eq!(active_file(&ws, cx), Some(project.path("b.txt")));

    // `run` has happened when it returns: the file is the new tab's.
    ex(
        r#"eval (defcommand 'user.where "Go on a tab and say where that is"
             (fn () (run "workspace.next_tab") (message (current-file))))"#,
        cx,
    );
    assert_eq!(ex("user.where", cx), path("c.txt"));
    assert_eq!(
        ex("eval (project-root)", cx),
        format!("{:?}", project.0.display().to_string())
    );

    // How it was invoked: the rest of the line, the !, the count.
    ex(
        r#"eval (defcommand "user.echo" "Say how this was invoked"
             (fn () (message command-arg "|" command-bang "|" command-count)))"#,
        cx,
    );
    assert_eq!(ex("user.echo! two words", cx), "two words|true|nil");
    assert_eq!(ex("user.echo", cx), "|false|nil");
    ex(r#"eval (bind 'normal "<Space>k" "user.echo")"#, cx);
    cx.simulate_keystrokes("3 space k");
    cx.run_until_parked();
    assert_eq!(message(cx), "|false|3");

    // One of the user's commands runs another on the spot, and has its own
    // invocation back afterwards.
    ex("eval (def log nil)", cx);
    ex(
        r#"eval (defcommand "user.inner" "Note the argument"
             (fn () (set! log (cons command-arg log))))"#,
        cx,
    );
    ex(
        r#"eval (defcommand "user.outer" "Note the argument, around user.inner"
             (fn ()
               (run "user.inner" "inner")
               (set! log (cons command-arg log))))"#,
        cx,
    );
    ex("user.outer outer", cx);
    assert_eq!(ex("eval log", cx), r#"("outer" "inner")"#);

    // Defining it again replaces it.
    ex(
        r#"eval (defcommand "user.skip" "Go back a tab" (fn () (run "bp")))"#,
        cx,
    );
    ex("user.skip", cx);
    assert_eq!(active_file(&ws, cx), Some(project.path("b.txt")));

    // What goes wrong in a command is said, and the editor carries on.
    ex(r#"eval (defcommand "user.bad" "Fail" (fn () (car 5)))"#, cx);
    assert!(ex("user.bad", cx).ends_with("expected a list, got 5"));
    ex(
        r#"eval (defcommand "user.loop" "Never end" (fn () (run "user.loop")))"#,
        cx,
    );
    assert!(ex("user.loop", cx).ends_with("calls nested too deeply"));
    assert_eq!(ex("eval (+ 1 2)", cx), "3");

    // Names that are taken, and names of nothing.
    assert_eq!(
        ex(r#"eval (defcommand "workspace.save" "Mine" (fn () 1))"#, cx),
        "1:1: workspace.save is one of the editor's own commands"
    );
    assert_eq!(
        ex(
            r#"eval (defcommand "motion.word_forward" "Mine" (fn () 1))"#,
            cx
        ),
        "1:1: motion.word_forward is one of the editor's own commands"
    );
    assert_eq!(
        ex(r#"eval (defcommand "w" "Mine" (fn () 1))"#, cx),
        "1:1: w is what the command line calls workspace.save"
    );
    assert_eq!(
        ex(r#"eval (defcommand "user.x" "Mine" 5)"#, cx),
        "1:1: expected a function, got 5"
    );
    assert_eq!(
        ex(r#"eval (run "no.such")"#, cx),
        "1:1: there is no command no.such"
    );

    // With no workspace behind a program, as for the init file, a command
    // can be defined but an editor's own cannot be run.
    let (defined, ran) = cx.update(|_, cx| {
        let source = r#"(defcommand "user.later" "For later" (fn () 1))"#;
        let defined = crate::script::eval(source, cx);
        let ran = crate::script::eval(r#"(run "workspace.save")"#, cx);
        (defined, ran.unwrap_err().to_string())
    });
    assert_eq!(defined, Ok(med_lisp::Value::from("user.later")));
    assert_eq!(ran, "1:1: there is no window to run workspace.save in");
}

/// A picture a pixel wide and high.
const PNG: &str = "data:image/png;base64,\
    iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

/// A picture a pixel wide and high that goes black, white, black…
const GIF: &str = "data:image/gif;base64,\
    R0lGODlhAQABAIAAAAAAAP///yH/C05FVFNDQVBFMi4wAwEAAAAh+QQACgAAACwAAAAAAQABAAACAkQBACH5BAAKAA\
    AALAAAAAABAAEAAAICTAEAOw==";

#[gpui::test]
fn panels_draw_images(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n")]);
    let png = data_url::DataUrl::process(PNG)
        .unwrap()
        .decode_to_vec()
        .unwrap()
        .0;
    fs::write(project.path("shot.png"), png).unwrap();
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let eval = |source: &str, cx: &mut VisualTestContext| {
        let source = source.split_whitespace().collect::<Vec<_>>().join(" ");
        cx.simulate_keystrokes(":");
        cx.simulate_input(&format!("eval {source}"));
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        ws.read_with(cx, |ws, _| ws.message.clone().unwrap_or_default())
    };
    // Draw again, and wait for what is loaded.
    let redraw = |cx: &mut VisualTestContext| {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    };
    let width = cx.update(|window, _| f32::from(window.viewport_size().width));

    // What it takes, and what it does not.
    assert!(
        eval(r#"(image "a.png" :fit 'bogus)"#, cx)
            .contains("fit: expected 'contain, 'cover, 'fill, 'scale-down, 'none, got bogus")
    );
    assert!(eval(r#"(image "")"#, cx).contains("image: expected a path or a URL"));
    assert!(eval(r#"(image "a.png" :bogus 1)"#, cx).contains("bogus is not a style"));
    assert!(eval(r#"(image "a.png" "b")"#, cx).contains("image: expected a style, got \"b\""));

    // A file, by a path from the project's folder: as large as it is.
    eval(r#"(def pic "shot.png")"#, cx);
    eval("(def clicks 0)", cx);
    eval(
        r#"(defpanel 'pics :at 'right :width 200 :shown true
             (fn (panel)
               (col :width 'full :height 'full :align 'start
                 (image pic :fit 'cover))))"#,
        cx,
    );
    redraw(cx);
    let drawn = cx
        .debug_bounds("image shot.png")
        .expect("the image is drawn");
    assert_eq!(drawn.size, gpui::size(px(1.), px(1.)));
    assert_eq!(cx.debug_bounds("image-failed"), None);

    // One that is not there says so.
    eval(r#"(set! pic "gone.png")"#, cx);
    redraw(cx);
    assert!(cx.debug_bounds("image-failed").is_some());

    // A picture that moves is drawn too, from a `data:` URL; with a size,
    // it is that size. A click on it is the layout's.
    eval(&format!("(set! pic {GIF:?})"), cx);
    eval(
        r#"(set-layout 'pics
             (fn (panel)
               (col :width 'full :height 'full :align 'start
                 (image pic :width 40 :height 30
                        :on-click (fn () (set! clicks (+ clicks 1)))))))"#,
        cx,
    );
    redraw(cx);
    let drawn = cx
        .debug_bounds("image a data: URL")
        .expect("the gif is drawn");
    assert_eq!(drawn.size, gpui::size(px(40.), px(30.)));
    assert_eq!(cx.debug_bounds("image-failed"), None);
    cx.simulate_click(
        point(px(width - 200. + 20.), px(TITLE + 15.)),
        Modifiers::none(),
    );
    cx.run_until_parked();
    assert_eq!(eval("clicks", cx), "1");
}

/// A picture two pixels wide and one high.
const WIDE_PNG: &str = "data:image/png;base64,\
    iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAADklEQVR4nGP4z8AAQv8BD/kD/YURmXYAAAAASUVORK5CYII=";

fn decoded(url: &str) -> Vec<u8> {
    data_url::DataUrl::process(url)
        .unwrap()
        .decode_to_vec()
        .unwrap()
        .0
}

#[gpui::test]
fn a_panels_images_are_its_own(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n")]);
    fs::write(project.path("shot.png"), decoded(PNG)).unwrap();
    fs::write(project.path("other.png"), decoded(PNG)).unwrap();
    fs::write(
        project.path("chart.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="90pt" height="30pt"/>"#,
    )
    .unwrap();
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let eval = |source: &str, cx: &mut VisualTestContext| {
        let source = source.split_whitespace().collect::<Vec<_>>().join(" ");
        cx.simulate_keystrokes(":");
        cx.simulate_input(&format!("eval {source}"));
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        ws.read_with(cx, |ws, _| ws.message.clone().unwrap_or_default())
    };
    let redraw = |cx: &mut VisualTestContext| {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    };

    // How large a picture is, without drawing it.
    assert_eq!(eval(r#"(image-size "shot.png")"#, cx), "(1 1)");
    assert_eq!(eval(&format!("(image-size {WIDE_PNG:?})"), cx), "(2 1)");
    assert_eq!(eval(r#"(image-size "chart.svg")"#, cx), "(120 40)");
    assert_eq!(eval(r#"(image-size "gone.png")"#, cx), "nil");
    assert_eq!(eval(r#"(image-size "https://e.com/a.png")"#, cx), "nil");

    // A tab with a picture, and Markdown with another: both by paths
    // from the project's folder.
    eval(
        r#"(defpanel 'viewer :at 'tab
             (fn (panel)
               (col :width 'full :height 'full :align 'start
                 (image (get panel :arg))
                 (markdown "![other](other.png)"))))"#,
        cx,
    );
    let id = eval(r#"(open-panel-tab 'viewer "shot.png")"#, cx);
    let id: u64 = id.parse().unwrap_or_else(|_| panic!("{id}"));
    redraw(cx);
    let view = ws.read_with(cx, |ws, _| ws.panel_tab_view(id)).unwrap();
    let images = view.read_with(cx, |view, _| view.image_cache().clone());
    assert_eq!(images.read_with(cx, |images, _| images.len()), 2);
    // The Markdown's picture is in the panel's own cache, by its path:
    // taking that path out leaves one.
    let other = gpui::Resource::Path(project.path("other.png").into());
    cx.update(|window, cx| images.update(cx, |images, cx| images.remove(&other, window, cx)));
    assert_eq!(images.read_with(cx, |images, _| images.len()), 1);
    redraw(cx);
    assert_eq!(images.read_with(cx, |images, _| images.len()), 2);
    let drawn = cx.debug_bounds("image shot.png").unwrap();
    assert_eq!(drawn.size, gpui::size(px(1.), px(1.)));

    // A picture that changes on disk is read again, once med looks.
    let shot = project.path("shot.png");
    fs::write(&shot, decoded(WIDE_PNG)).unwrap();
    let later = std::time::SystemTime::now() + Duration::from_secs(10);
    fs::File::options()
        .write(true)
        .open(&shot)
        .unwrap()
        .set_modified(later)
        .unwrap();
    redraw(cx);
    let drawn = cx.debug_bounds("image shot.png").unwrap();
    assert_eq!(drawn.size, gpui::size(px(1.), px(1.)));
    eval(r#"(run "workspace.sync")"#, cx);
    redraw(cx);
    let drawn = cx.debug_bounds("image shot.png").unwrap();
    assert_eq!(drawn.size, gpui::size(px(2.), px(1.)));
    assert_eq!(eval(r#"(image-size "shot.png")"#, cx), "(2 1)");

    // The pictures go with the tab.
    let weak = images.downgrade();
    drop((images, view));
    eval(&format!("(close-panel-tab {id})"), cx);
    redraw(cx);
    assert!(weak.upgrade().is_none());
}

#[gpui::test]
fn programs_open_files_of_their_own(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        ("pic.svg", "<svg/>\n"),
        ("two.svg", "<svg/>\n"),
    ]);
    fs::write(project.path("pic.png"), decoded(PNG)).unwrap();
    fs::write(project.path("B.PNG"), decoded(PNG)).unwrap();
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let eval = |source: &str, cx: &mut VisualTestContext| {
        let source = source.split_whitespace().collect::<Vec<_>>().join(" ");
        cx.simulate_keystrokes(":");
        cx.simulate_input(&format!("eval {source}"));
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        ws.read_with(cx, |ws, _| ws.message.clone().unwrap_or_default())
    };
    // An ex command, and what the status bar says after it: `:eval`
    // would say what its program comes to instead.
    let ex = |command: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(":");
        cx.simulate_input(command);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        ws.read_with(cx, |ws, _| ws.message.clone().unwrap_or_default())
    };
    let path = |name: &str| format!("{:?}", project.path(name).display().to_string());

    // Without a program, a picture is no text.
    assert!(ex("e pic.png", cx).contains("not a UTF-8 text file"));

    // With one, it is the program's: it is told the absolute path, and
    // no editor is opened.
    eval("(def opened nil)", cx);
    eval(
        r#"(open-with '("png" ".SVG") (fn (path) (set! opened path)))"#,
        cx,
    );
    ex("e pic.png", cx);
    assert_eq!(eval("opened", cx), path("pic.png"));
    // The plugin screen can tell who did it.
    assert!(eval(r#"(plugin-owner 'opener ".PNG")"#, cx).contains(":module \"user\""));
    assert_eq!(tab_titles(&ws, cx).len(), 1);
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));
    // Whatever the case of the extension; and `open-file`, as the file
    // tree and the picker do, says it was opened.
    assert_eq!(eval(r#"(open-file "B.PNG")"#, cx), "true");
    assert_eq!(eval("opened", cx), path("B.PNG"));

    // An SVG can still be changed as text, and then stays in its tab.
    eval("(set! opened nil)", cx);
    assert_eq!(eval(r#"(open-as-text "pic.svg")"#, cx), "true");
    assert_eq!(active_file(&ws, cx), Some(project.path("pic.svg")));
    ex("e a.txt", cx);
    assert_eq!(eval(r#"(open-file "pic.svg")"#, cx), "true");
    assert_eq!(active_file(&ws, cx), Some(project.path("pic.svg")));
    assert_eq!(tab_titles(&ws, cx).len(), 2);
    assert_eq!(eval("opened", cx), "nil");

    // From a viewer's tab, the command opens the file the tab shows.
    eval(
        r#"(defpanel 'viewer :at 'tab
             (fn (panel) (text (get panel :arg))))"#,
        cx,
    );
    eval(r#"(open-panel-tab 'viewer "two.svg")"#, cx);
    eval(r#"(run "workspace.open_as_text")"#, cx);
    assert_eq!(active_file(&ws, cx), Some(project.path("two.svg")));
    assert_eq!(eval("opened", cx), "nil");
    // A tab not opened with a path has none to open.
    eval(r#"(open-panel-tab 'viewer 1)"#, cx);
    eval(r#"(run "workspace.open_as_text")"#, cx);
    assert_eq!(active_file(&ws, cx), None);

    // What goes wrong in the program is said.
    eval(r#"(open-with "png" (fn (path) (error "no viewer")))"#, cx);
    assert!(ex("e pic.png", cx).contains("no viewer"));
    // nil gives the files back to editors.
    eval(r#"(open-with "png" nil)"#, cx);
    assert!(ex("e pic.png", cx).contains("not a UTF-8 text file"));
    // What it takes.
    assert!(eval("(open-with 1 nil)", cx).contains("expected extensions"));
    assert!(eval(r#"(open-with "" nil)"#, cx).contains("cannot be empty"));
    assert!(eval(r#"(open-with "png" 1)"#, cx).contains("expected a function or nil"));

    // Running the init file again forgets them.
    assert!(
        cx.update(|_, cx| crate::script::opener(&project.path("x.svg"), cx))
            .is_some()
    );
    cx.update(|_, cx| crate::script::run_init(&project.path("nope.mlisp"), cx));
    assert!(
        cx.update(|_, cx| crate::script::opener(&project.path("x.svg"), cx))
            .is_none()
    );
}

#[gpui::test]
fn the_image_viewer_example(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n"), ("c.svg", "<svg/>\n")]);
    fs::create_dir_all(project.path("shots")).unwrap();
    fs::write(project.path("shots/a.png"), decoded(PNG)).unwrap();
    fs::write(project.path("b.png"), decoded(WIDE_PNG)).unwrap();
    let (ws, cx) = open_with(&[IMAGES], &project, &["a.txt"], cx);
    let whole = |name: &str| format!("{:?}", project.path(name).display().to_string());
    let keys = |keys: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
    };

    // space i lists the project's pictures, and nothing else.
    keys("space i", cx);
    assert!(shown("images", cx));
    let files = lisp("images-files", cx);
    assert!(
        files.contains("\"b.png\"") && files.contains("\"shots/a.png\""),
        "{files}"
    );
    assert!(
        files.contains("c.svg") && !files.contains("a.txt"),
        "{files}"
    );

    // enter opens the selected one in a tab, by its whole path, told how
    // large it is.
    lisp(
        r#"(set! images-selected (find-index (fn (p) (= p "b.png")) images-files))"#,
        cx,
    );
    keys("enter", cx);
    assert_eq!(tab_titles(&ws, cx).last().unwrap(), "b.png");
    let arg = ws.read_with(cx, |ws, cx| ws.active_panel_tab(cx).map(|tab| tab.arg));
    assert_eq!(arg.map(|arg| arg.to_string()), Some(whole("b.png")));
    assert_eq!(
        lisp(&format!("(get images-sizes {})", whole("b.png")), cx),
        "(2 1)"
    );

    // Its keys zoom it: from fitted, from as large as it is.
    let zoom =
        |cx: &mut VisualTestContext| lisp(&format!("(get images-zooms {})", whole("b.png")), cx);
    assert_eq!(zoom(cx), "nil");
    keys("1", cx);
    assert_eq!(zoom(cx), "100");
    keys("= =", cx);
    assert_eq!(zoom(cx), "156");
    keys("-", cx);
    assert_eq!(zoom(cx), "124");
    keys("0", cx);
    assert_eq!(zoom(cx), "nil");
    keys("1", cx);
    let path = project.path("b.png").display().to_string();
    let selector: &'static str = Box::leak(format!("image {path}").into_boxed_str());
    let drawn = cx.debug_bounds(selector).expect("drawn");
    assert_eq!(drawn.size, gpui::size(px(2.), px(1.)));

    // h j k l move a zoomed picture, no further than its edge to the
    // middle; l and j show more of its right and its bottom.
    let pan =
        |cx: &mut VisualTestContext| lisp(&format!("(get images-pans {})", whole("b.png")), cx);
    lisp(
        &format!(
            "(do (set! images-zooms (images-put images-zooms {} 1000)) \
                 (set! images-pan-step 4))",
            whole("b.png")
        ),
        cx,
    );
    // A key draws it again: there and back.
    keys("k j", cx);
    assert_eq!(pan(cx), "nil");
    let middle = cx.debug_bounds(selector).expect("drawn");
    assert_eq!(middle.size, gpui::size(px(20.), px(10.)));
    keys("l", cx);
    assert_eq!(pan(cx), "(-4 0)");
    keys("j j", cx);
    assert_eq!(pan(cx), "(-4 -5)");
    let moved = cx.debug_bounds(selector).expect("drawn");
    assert_eq!(moved.size, middle.size);
    assert_eq!(moved.origin, middle.origin + gpui::point(px(-4.), px(-5.)));
    keys("h k left", cx);
    assert_eq!(pan(cx), "(4 -1)");
    // A zoom keeps the middle where it is; fitting it puts it back.
    keys("=", cx);
    assert_eq!(pan(cx), "(5 -1)");
    keys("0", cx);
    assert_eq!(pan(cx), "nil");
    // Fitted, there is nothing to move.
    keys("l", cx);
    assert_eq!(pan(cx), "nil");
    keys("1 l", cx);
    assert_eq!(pan(cx), "(-1 0)");

    // The trackpad and a drag move it too, the way they go.
    let pan_is = |expected: &str, cx: &mut VisualTestContext| {
        let path = whole("b.png");
        lisp(&format!("(= (get images-pans {path}) '{expected})"), cx) == "true"
    };
    lisp(
        &format!(
            "(set! images-zooms (images-put images-zooms {} 1000))",
            whole("b.png")
        ),
        cx,
    );
    keys("h", cx);
    assert_eq!(pan(cx), "(3 0)");
    let at = cx.debug_bounds(selector).expect("drawn").center();
    cx.simulate_event(gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(2.5), px(-1.))),
        ..Default::default()
    });
    cx.run_until_parked();
    assert!(pan_is("(5.5 -1)", cx), "{}", pan(cx));
    let none = gpui::Modifiers::none();
    let left = gpui::MouseButton::Left;
    cx.simulate_mouse_down(at, left, none);
    cx.simulate_mouse_move(at + gpui::point(px(-3.), px(2.)), left, none);
    cx.simulate_mouse_move(at + gpui::point(px(-5.), px(4.)), left, none);
    cx.simulate_mouse_up(at + gpui::point(px(-5.), px(4.)), left, none);
    cx.run_until_parked();
    assert!(pan_is("(0.5 3)", cx), "{}", pan(cx));
    // With the button up the pointer moves it no more.
    cx.simulate_mouse_move(at, None, none);
    cx.run_until_parked();
    assert!(pan_is("(0.5 3)", cx), "{}", pan(cx));

    // q closes it, and what was kept for it goes.
    keys("q", cx);
    assert_eq!(tab_titles(&ws, cx).len(), 1);
    assert_eq!(lisp("images-zooms", cx), "nil");
    assert_eq!(lisp("images-sizes", cx), "nil");
    assert_eq!(lisp("images-pans", cx), "nil");

    // :e of a picture opens its tab too, the same one as from the list;
    // t there opens it as text.
    keys(": e space c . s v g enter", cx);
    assert_eq!(tab_titles(&ws, cx).last().unwrap(), "c.svg");
    assert_eq!(active_file(&ws, cx), None);
    keys("t", cx);
    assert_eq!(active_file(&ws, cx), Some(project.path("c.svg")));
}

#[gpui::test]
fn lisp_stats_tells_what_drawing_a_panel_cost(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let command = |line: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(":");
        cx.simulate_input(line);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
    };
    command(
        r#"eval (defpanel 'letters :at 'right :width 120 :shown true (fn (panel) (col (text "letters") (rows '("a" "b" "c") :width 'full :height 90 (fn (letter) (row :height 30 (text (str letter letter))))))))"#,
        cx,
    );
    assert!(shown("letters", cx));

    command("lisp-stats", cx);
    let report = text(&ws, cx);
    let line = report
        .lines()
        .find(|line| line.starts_with("letters "))
        .unwrap_or_else(|| panic!("no line for the panel in:\n{report}"));
    let numbers: Vec<f64> = line
        .split_whitespace()
        .skip(1)
        .map(|number| number.parse().unwrap())
        .collect();
    // The layout took steps; the three rows were drawn, and took some too.
    let [layout_steps, _, rows, row_steps, _] = numbers[..] else {
        panic!("{line}");
    };
    assert!(layout_steps > 0.0, "{line}");
    // (A list may draw its first row once more, to measure it.)
    assert!(rows >= 3.0, "{line}");
    assert!(row_steps >= 3.0, "{line}");
}

/// What the example panels cost to draw on a real repository, this one,
/// and how much of the git and dired tabs is Lisp: to see where the time
/// goes before making the interpreter faster. Run it in release, and read
/// what it prints:
/// `cargo test -p med --release --lib -- --ignored --nocapture measure_example_panels`.
#[gpui::test]
#[ignore = "a measurement, not a test"]
fn measure_example_panels(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cloned = std::process::Command::new("git")
        .args(["clone", "-q"])
        .arg(&repo)
        .arg(&project.0)
        .status()
        .unwrap();
    assert!(cloned.success());
    // A change, for the tab of the repository to list.
    fs::write(project.path("README.md"), "changed\n").unwrap();
    let (ws, cx) = open_with(
        &[GIT, TREE, DIRED, WHICH_KEY, STATUSLINE, TITLEBAR],
        &project,
        &["crates/med/src/workspace.rs"],
        cx,
    );
    let root = format!("{:?}", project.0.display().to_string());
    let timed = |what: &str, source: &str, cx: &mut VisualTestContext| {
        // Once to warm up, then the average of a few.
        eval_here(&ws, source, cx);
        let started = std::time::Instant::now();
        for _ in 0..5 {
            eval_here(&ws, source, cx);
        }
        let ms = started.elapsed().as_secs_f64() * 1000.0 / 5.0;
        println!("{what:<44} {ms:>9.3} ms");
    };

    eval_here(&ws, "(run \"tree.toggle\")", cx);
    eval_here(&ws, "(run \"git.toggle\")", cx);
    let busy = format!("(git-of {root} :busy)");
    assert!(wait_for(cx, |cx| lisp(&busy, cx) == "nil"
        && text(&ws, cx).contains("README.md")));
    let reading = format!("(git-of {root} :log-reading)");
    let commits = format!("(length (git-of {root} :commits))");
    let render = |count: u32, cx: &mut VisualTestContext| {
        eval_here(
            &ws,
            &format!("(set! git-log-limit {count}) (git-log-anew {root})"),
            cx,
        );
        let done = wait_for(cx, |cx| lisp(&reading, cx) == "false");
        assert!(done, "{} {}", lisp(&reading, cx), lisp(&commits, cx));
        let listed = lisp(&commits, cx);
        timed(
            &format!("git-render, {listed} commits"),
            &format!("(git-render {root} nil)"),
            cx,
        );
        timed(
            "  git-layout alone (Lisp)",
            &format!("(git-layout {root})"),
            cx,
        );
    };
    render(100, cx);
    render(1000, cx);
    eval_here(&ws, "(run \"git.toggle\")", cx);

    eval_here(&ws, "(run \"dired.open\")", cx);
    assert!(wait_for(cx, |cx| text(&ws, cx).contains("workspace.rs")));
    let dir = format!("{:?}", project.path("crates/med/src").display().to_string());
    timed(
        "dired-render (crates/med/src)",
        &format!("(dired-render {dir} 1)"),
        cx,
    );
    timed(
        "  dired-text alone (Lisp)",
        &format!("(dired-text {dir})"),
        cx,
    );
    timed(
        "  dired-decorate alone (Lisp and decorate)",
        &format!("(dired-decorate {dir})"),
        cx,
    );
    eval_here(&ws, "(run \"workspace.close_tab\")", cx);

    cx.simulate_keystrokes("g");
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
    assert!(shown("which-key", cx));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();

    println!("{}", cx.update(|_, cx| crate::script::draw_cost_report(cx)));

    // What loading the examples costs: run again, as at startup.
    let started = std::time::Instant::now();
    for source in [GIT, TREE, DIRED, WHICH_KEY, STATUSLINE, TITLEBAR] {
        let source = program(source);
        cx.update(|_, cx| crate::script::eval(&source, cx)).unwrap();
    }
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    println!("{:<44} {ms:>9.3} ms", "running the six examples again");
}

#[gpui::test]
fn the_user_defines_panels(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n"), ("b.txt", "b\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    // Type `:eval <source>` on one line, and read the status bar.
    let eval = |source: &str, cx: &mut VisualTestContext| {
        let source = source.split_whitespace().collect::<Vec<_>>().join(" ");
        cx.simulate_keystrokes(":");
        cx.simulate_input(&format!("eval {source}"));
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        ws.read_with(cx, |ws, _| ws.message.clone().unwrap_or_default())
    };
    let click = |x: f32, y: f32, cx: &mut VisualTestContext| {
        cx.simulate_click(point(px(x), px(y)), Modifiers::none());
        cx.run_until_parked();
    };
    let width = cx.update(|window, _| f32::from(window.viewport_size().width));

    // A sidebar on the right. What it shows is the program's own: a count
    // its click adds to.
    eval("(def clicks 0)", cx);
    eval("(def seen nil)", cx);
    assert_eq!(
        eval(
            r#"(defpanel 'counter :at 'right :width 200
                 (fn (panel)
                   (col :width 'full :height 'full
                     (text (str "clicked " clicks) :height 200
                           :on-click (fn ()
                                       (set! clicks (+ clicks 1))
                                       (set! seen (get panel :file)))))))"#,
            cx
        ),
        "\"counter\""
    );
    // It is not up until it is shown: a click where it will be lands in
    // the editor.
    assert_eq!(eval("(panel-shown? 'counter)", cx), "false");
    click(width - 100., 100., cx);
    assert_eq!(eval("clicks", cx), "0");
    assert_eq!(eval("(show-panel 'counter)", cx), "true");
    click(width - 100., 100., cx);
    click(width - 100., 100., cx);
    assert_eq!(eval("clicks", cx), "2");
    // The panel was told which file is being edited.
    assert_eq!(
        eval("seen", cx),
        format!("{:?}", project.path("a.txt").display().to_string())
    );

    // On the left a panel goes before the editor, and `:shown` has it up
    // from the start.
    eval(
        r#"(defpanel 'beside :at 'left :width 100 :shown true
             (fn (panel)
               (col :width 'full :height 'full
                 (text "x" :height 30 :on-click (fn () (set! clicks 100))))))"#,
        cx,
    );
    click(50., TITLE + 15., cx);
    assert_eq!(eval("clicks", cx), "100");

    // A list of the program's, a row to a value. It is to the right of
    // the first panel: they are drawn in the order they were defined.
    eval("(def picked nil)", cx);
    eval(
        r#"(defpanel 'letters :at 'right :width 120 :shown true
             (fn (panel)
               (rows '("a" "b" "c") :width 'full :height 90
                 (fn (letter)
                   (row :width 'full :height 30
                        :on-click (fn () (set! picked letter))
                     (text letter))))))"#,
        cx,
    );
    click(width - 60., TITLE + 30. + 15., cx);
    assert_eq!(eval("picked", cx), "\"b\"");
    click(width - 120. - 100., 100., cx);
    assert_eq!(eval("clicks", cx), "101");

    // set-layout changes how a panel of the user's looks, too.
    eval(
        r#"(set-layout 'counter
             (fn (panel)
               (col :width 'full :height 'full
                 (text "reset" :height 30 :on-click (fn () (set! clicks 0))))))"#,
        cx,
    );
    click(width - 120. - 100., TITLE + 15., cx);
    assert_eq!(eval("clicks", cx), "0");

    // A popup, over the editor. Its own click can put it away...
    eval("(def answer nil)", cx);
    eval(
        r#"(defpanel 'ask :at 'popup :width 300
             (fn (panel)
               (col (text "Yes" :height 30
                          :on-click (fn () (set! answer "yes") (hide-panel 'ask))))))"#,
        cx,
    );
    eval("(show-panel 'ask)", cx);
    click(width / 2., 72. + 15., cx);
    assert_eq!(eval("answer", cx), "\"yes\"");
    assert_eq!(eval("(panel-shown? 'ask)", cx), "false");
    // ...and so can escape, or a click beside it. Sidebars stay.
    eval("(show-panel 'ask)", cx);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(eval("(panel-shown? 'ask)", cx), "false");
    assert_eq!(eval("(toggle-panel 'ask)", cx), "true");
    click(width / 2., 400., cx);
    assert_eq!(eval("(panel-shown? 'ask)", cx), "false");
    assert_eq!(eval("(panel-shown? 'counter)", cx), "true");
    // With no popup up, escape is the editor's as before.
    cx.simulate_keystrokes("i z escape x");
    assert_eq!(text(&ws, cx), "a\n");

    // At the bottom a panel goes across the window, under the sidebars
    // and above the status bar, and is as tall as what is in it. The
    // keyboard is not its concern: escape is still the editor's.
    let height = cx.update(|window, _| f32::from(window.viewport_size().height));
    eval(
        r#"(defpanel 'strip :at 'bottom
             (fn (panel)
               (col :width 'full
                 (text "below" :height 40 :on-click (fn () (set! answer "below"))))))"#,
        cx,
    );
    click(50., height - 26. - 20., cx);
    assert_eq!(eval("answer", cx), "\"yes\"");
    eval("(show-panel 'strip)", cx);
    click(50., height - 26. - 20., cx);
    assert_eq!(eval("answer", cx), "\"below\"");
    // Above it the sidebar is as it was.
    eval("(set! answer nil)", cx);
    click(50., height - 26. - 60., cx);
    assert_eq!(eval("answer", cx), "nil");
    cx.simulate_keystrokes("i z escape x");
    assert_eq!(text(&ws, cx), "a\n");
    assert_eq!(eval("(panel-shown? 'strip)", cx), "true");
    eval("(hide-panel 'strip)", cx);

    // Mistakes are explained.
    assert_eq!(
        eval("(show-panel 'nope)", cx),
        "1:1: nope is not a panel (counter beside letters ask strip)"
    );
    assert_eq!(
        eval("(defpanel 'x :at 'top (fn (panel) (col)))", cx),
        "1:1: at: expected 'left, 'right, 'bottom, 'popup, 'full, 'status, 'title, 'tab, got top"
    );
    assert_eq!(
        eval("(defpanel 'x :colour 1 (fn (panel) (col)))", cx),
        "1:1: colour is not an option of defpanel (at width shown contexts)"
    );
    assert_eq!(
        eval("(defpanel 'x 5)", cx),
        "1:1: defpanel: expected a function, last, got 5"
    );
    assert_eq!(
        eval("(set-layout 'x (fn (panel) (col)))", cx),
        "1:1: x is not a panel (counter beside letters ask strip)"
    );

    // Running the init file again forgets the panels it did not define
    // this time. One it does define is up if it was up before.
    let ran = cx.update(|_, cx| crate::script::run_init(&project.path("nope.mlisp"), cx));
    assert!(!ran);
    cx.run_until_parked();
    assert_eq!(
        eval("(panel-shown? 'counter)", cx),
        "1:1: counter is not a panel ()"
    );
    eval("(defpanel 'counter (fn (panel) (col)))", cx);
    assert_eq!(eval("(panel-shown? 'counter)", cx), "true");
    eval("(defpanel 'fresh (fn (panel) (col)))", cx);
    assert_eq!(eval("(panel-shown? 'fresh)", cx), "false");
}

/// The init file is `init.mlisp`; an `init.lisp`, as it was named before,
/// is run only while there is no `init.mlisp`.
#[test]
fn finds_the_init_file_by_either_name() {
    let dir = std::env::temp_dir().join(format!("med-init-name-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let find = || crate::script::init_file_in(&dir);
    assert_eq!(find(), dir.join("init.mlisp"));
    std::fs::write(dir.join("init.lisp"), "").unwrap();
    assert_eq!(find(), dir.join("init.lisp"));
    std::fs::write(dir.join("init.mlisp"), "").unwrap();
    assert_eq!(find(), dir.join("init.mlisp"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn runs_an_init_file(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        ("b.txt", "b\n"),
        (
            "config/init.mlisp",
            "; My keys.\n\
             (defn leader (key command)\n\
             \x20 (bind 'normal (str \"<Space>\" key) command))\n\
             (leader \"n\" \"workspace.next_tab\")\n\
             (set-option 'font-size 20)\n\
             (leader \"p\" \"workspace.previous_tab\")\n\
             (set-option 'font-size 30)\n",
        ),
    ]);
    let (ws, cx) = open(&project, &["a.txt", "b.txt"], cx);

    let init = project.path("config/init.mlisp");
    let said = cx.update(|_, cx| {
        crate::script::load_file(&init, cx);
        crate::script::take_message(cx)
    });
    // The sixth line names a command that does not exist, which the
    // function it calls finds out...
    assert_eq!(
        said,
        Some(format!(
            "{}:3:3: there is no command workspace.previous_tab (from 6:1)",
            init.display()
        ))
    );
    // ...and what came before it took effect, what came after did not.
    cx.simulate_keystrokes("space n");
    assert_eq!(active_file(&ws, cx), Some(project.path("b.txt")));
    cx.update(|_, cx| assert_eq!(cx.global::<crate::Settings>().font_size, 20.));

    // A file that is not there is said to be so.
    let missing = project.path("config/nope.mlisp");
    let said = cx.update(|_, cx| {
        crate::script::load_file(&missing, cx);
        crate::script::take_message(cx)
    });
    assert!(
        said.unwrap()
            .starts_with(&format!("{}: ", missing.display()))
    );
    assert_eq!(cx.update(|_, cx| crate::script::take_message(cx)), None);
}

#[gpui::test]
fn panels_open_in_tabs(cx: &mut TestAppContext) {
    use crate::session::Saved;
    let project = Project::new(&[("a.txt", "a\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let eval = |source: &str, cx: &mut VisualTestContext| eval_here(&ws, source, cx);
    let click = |x: f32, y: f32, cx: &mut VisualTestContext| {
        cx.simulate_click(point(px(x), px(y)), Modifiers::none());
        cx.run_until_parked();
    };
    let width = cx.update(|window, _| f32::from(window.viewport_size().width));
    let active_panel = |cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, _| {
            ws.active_item().is_some_and(|item| item.panel().is_some())
        })
    };

    // A panel for tabs: each tab is told the value it was opened with.
    eval("(def clicked nil)", cx);
    assert_eq!(
        eval(
            r#"(defpanel 'pr :at 'tab
                 (fn (panel)
                   (col :width 'full :height 'full
                     (text (str "PR " (get panel :arg)) :height 300
                           :on-click (fn ()
                                       (set! clicked (list (get panel :arg)
                                                           (get panel :tab)
                                                           (get panel :file))))))))"#,
            cx
        ),
        "\"pr\""
    );

    // It opens in a tab of the pane being edited, after the file, and has
    // the keys.
    let one = eval(r#"(open-panel-tab 'pr 1 :title "PR 1")"#, cx);
    assert!(one.parse::<u64>().is_ok(), "{one}");
    assert_eq!(tab_titles(&ws, cx).last().unwrap(), "PR 1");
    assert_eq!(tab_titles(&ws, cx).len(), 2);
    assert!(active_panel(cx));
    assert!(ws.read_with(cx, |ws, _| ws.active_editor().is_none()));
    click(width / 2., TITLE + 120., cx);
    // A tab is no file's.
    assert_eq!(eval("clicked", cx), format!("(1 {one} nil)"));

    // Another, with a value of its own, beside it: the two side by side.
    let two = eval("(open-panel-tab 'pr 2 :split 'right)", cx);
    assert_ne!(one, two);
    assert_eq!(panes(&ws, cx).len(), 2);
    // Without a title, the tab is called after its panel.
    assert_eq!(tab_titles(&ws, cx), ["pr"]);
    click(width * 3. / 4., TITLE + 120., cx);
    assert_eq!(eval("clicked", cx), format!("(2 {two} nil)"));
    click(width / 4., TITLE + 120., cx);
    assert_eq!(eval("clicked", cx), format!("(1 {one} nil)"));

    // The same panel and value again is the same tab: brought over to the
    // pane being edited, its title kept. The pane it left shows the file.
    eval("(run \"workspace.next_pane\")", cx);
    assert_eq!(eval("(open-panel-tab 'pr 1)", cx), one);
    assert_eq!(tab_titles(&ws, cx), ["pr", "PR 1"]);
    assert!(active_panel(cx));
    eval("(run \"workspace.next_pane\")", cx);
    assert_eq!(tab_titles(&ws, cx), ["a.txt"]);
    // A value is compared by what it is, not by being the same one, and
    // a title of nil is none.
    eval("(open-panel-tab 'pr '(3 \"x\"))", cx);
    let three = eval("(open-panel-tab 'pr (list 3 \"x\") :title nil)", cx);
    assert_eq!(tab_titles(&ws, cx), ["a.txt", "pr"]);

    // The tabs are not kept for next time: only the file is.
    fn files(saved: &Saved) -> Vec<String> {
        match saved {
            Saved::Pane(pane) => pane
                .tabs
                .iter()
                .map(|tab| tab.path.file_name().unwrap().to_string_lossy().into_owned())
                .collect(),
            Saved::Split(_, parts) => parts.iter().flat_map(files).collect(),
        }
    }
    let saved = ws.read_with(cx, |ws, cx| ws.session(cx).map(|session| session.layout));
    assert_eq!(files(&saved.unwrap()), ["a.txt"]);

    // Closing one by its number, wherever it is.
    assert_eq!(eval(&format!("(close-panel-tab {one})"), cx), "true");
    assert_eq!(eval(&format!("(close-panel-tab {one})"), cx), "false");
    assert_eq!(eval(&format!("(close-panel-tab {three})"), cx), "true");
    assert_eq!(tab_titles(&ws, cx), ["a.txt"]);
    eval("(run \"workspace.next_pane\")", cx);
    assert_eq!(tab_titles(&ws, cx), ["pr"]);

    // A panel for tabs is never put up beside the editor, and one beside
    // it never opens in a tab.
    assert!(eval("(show-panel 'pr)", cx).contains("open-panel-tab opens it"));
    assert!(eval("(focus-panel 'pr)", cx).contains("open-panel-tab opens it"));
    assert!(
        eval(
            "(defpanel 'up :at 'tab :shown true (fn (panel) (text \"x\")))",
            cx
        )
        .contains("never shown")
    );
    eval("(defpanel 'side :at 'right (fn (panel) (text \"x\")))", cx);
    assert!(eval("(open-panel-tab 'side)", cx).contains("not a panel for tabs"));
    assert!(eval("(open-panel-tab 'pr 1 :at 'left)", cx).contains("not an option"));
}

#[gpui::test]
fn panel_tabs_take_the_keys(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "abc\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let eval = |source: &str, cx: &mut VisualTestContext| eval_here(&ws, source, cx);
    let keys = |keys: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
    };
    let file = |cx: &mut VisualTestContext| {
        let path = project.path("a.txt");
        ws.read_with(cx, |ws, cx| {
            ws.find_editor(&path, cx).unwrap().read(cx).buf.text()
        })
    };

    // A command bound in the panel's table is told which tab the key was
    // typed in.
    eval("(def pressed nil)", cx);
    eval(
        r#"(defpanel 'pr :at 'tab
             (fn (panel) (col (text (str "PR " (get panel :arg))))))"#,
        cx,
    );
    eval(
        r#"(defcommand "user.which" "Note the tab"
             (fn () (set! pressed (get (panel-tab) :arg))))"#,
        cx,
    );
    eval(r#"(bind 'pr "x" "user.which")"#, cx);
    let one = eval("(open-panel-tab 'pr 1)", cx);
    let two = eval("(open-panel-tab 'pr 2 :split 'right)", cx);
    keys("x", cx);
    assert_eq!(eval("pressed", cx), "2");
    // A key the panel's own table does not know goes on to panel-tab's:
    // ctrl-w moves to the pane on the left, whose tab has the keys.
    keys("ctrl-w h", cx);
    keys("x", cx);
    assert_eq!(eval("pressed", cx), "1");
    // Keys no table knows do nothing to the file beside it.
    keys("d d", cx);
    assert_eq!(file(cx), "abc\n");

    // What the panes show, and every tab of a panel, by number.
    assert_eq!(
        eval("(map (fn (pane) (get pane :panel)) (panes))", cx),
        format!("({one} {two})")
    );
    assert_eq!(
        eval("(panel-tab)", cx),
        format!("(:id {one} :name \"pr\" :arg 1 :title \"pr\")")
    );
    assert_eq!(
        eval(&format!("(set-panel-tab-title {two} \"Two\")"), cx),
        "true"
    );
    assert_eq!(eval("(set-panel-tab-title 1 \"x\")", cx), "false");
    assert_eq!(
        eval("(map (fn (tab) (get tab :title)) (panel-tabs))", cx),
        "(\"pr\" \"Two\")"
    );
    // nil calls it after its panel again.
    eval(&format!("(set-panel-tab-title {two} nil)"), cx);
    assert_eq!(
        eval("(map (fn (tab) (get tab :title)) (panel-tabs))", cx),
        "(\"pr\" \"pr\")"
    );
    // The file's tab is no panel's.
    eval("(run \"workspace.prev_tab\")", cx);
    assert_eq!(eval("(panel-tab)", cx), "nil");
    keys("x", cx);
    assert_eq!(file(cx), "bc\n");

    // A tab with an input gives it the keys, and a program reads and fills
    // it by the tab's number.
    eval("(def typed nil)", cx);
    eval(
        r#"(defpanel 'ask :at 'tab
             (fn (panel)
               (col :width 'full
                 (input 'answer :on-change (fn (text) (set! typed text))))))"#,
        cx,
    );
    let ask = eval("(open-panel-tab 'ask)", cx);
    cx.simulate_input("hello");
    cx.run_until_parked();
    assert_eq!(eval("typed", cx), "\"hello\"");
    assert_eq!(file(cx), "bc\n");
    assert_eq!(
        eval(&format!("(input-text {ask} 'answer)"), cx),
        "\"hello\""
    );
    eval(&format!("(set-input {ask} 'answer \"bye\")"), cx);
    assert_eq!(eval(&format!("(input-text {ask} 'answer)"), cx), "\"bye\"");
    // Keys that wait for more take the keyboard from the input until they
    // are done (with an input method on, the letter after ctrl-w would go
    // to the input first), and give it back.
    let input_focused = |cx: &mut VisualTestContext| {
        let id: u64 = ask.parse().unwrap();
        cx.update(|window, cx| {
            let view = ws.read(cx).panel_tab_view(id).unwrap();
            let input = view.read(cx).input("answer").unwrap().clone();
            gpui::Focusable::focus_handle(input.read(cx), cx).is_focused(window)
        })
    };
    assert!(input_focused(cx));
    keys("ctrl-w", cx);
    assert!(!input_focused(cx));
    keys("escape", cx);
    assert!(input_focused(cx));
    // ctrl-w leaves it all the same, nothing of it typed in the input.
    keys("ctrl-w l", cx);
    assert_eq!(eval("(get (panel-tab) :arg)", cx), "2");
    assert_eq!(eval("typed", cx), "\"hello\"");
    assert_eq!(eval(&format!("(input-text {ask} 'answer)"), cx), "\"bye\"");
    assert!(eval("(input-text 'ask 'answer)", cx).contains("open-panel-tab opens it"));
    assert!(eval("(input-text 7 'answer)", cx).contains("no tab of a panel numbered 7"));
    // Its name is no panel's.
    assert!(
        eval("(defpanel 'panel-tab :at 'tab (fn (panel) (col)))", cx)
            .contains("no name for a panel")
    );
}

#[gpui::test]
fn panel_tabs_say_when_they_go_and_outlive_a_reload(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "abc\n"),
        (
            "config/again.mlisp",
            r#"(def clicked nil)
               (defpanel 'pr :at 'tab
                 (fn (panel)
                   (col :width 'full :height 'full
                     (text "again" :height 300
                           :on-click (fn () (set! clicked (get panel :arg)))))))"#,
        ),
        ("config/none.mlisp", "(def clicked nil)\n"),
    ]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let eval = |source: &str, cx: &mut VisualTestContext| eval_here(&ws, source, cx);
    let run = |command: &str, cx: &mut VisualTestContext| {
        ws.update_in(cx, |ws, window, cx| {
            ws.run_command(command, &crate::commands::Args::default(), window, cx);
        });
        cx.run_until_parked();
    };
    let width = cx.update(|window, _| f32::from(window.viewport_size().width));

    // Every way a tab closes tells the programs that asked: its number,
    // its panel and its value.
    eval("(def gone nil)", cx);
    eval(
        "(add-hook 'panel-tab-closed (fn (id name arg) (set! gone (cons (list id name arg) gone))))",
        cx,
    );
    eval("(defpanel 'pr :at 'tab (fn (panel) (col)))", cx);
    let one = eval("(open-panel-tab 'pr 1)", cx);
    let two = eval("(open-panel-tab 'pr '(2 \"b\"))", cx);
    let three = eval("(open-panel-tab 'pr 3)", cx);
    eval(&format!("(close-panel-tab {one})"), cx);
    assert_eq!(eval("gone", cx), format!("(({one} \"pr\" 1))"));
    // :q, from the tab shown.
    run("workspace.quit", cx);
    assert_eq!(eval("(car gone)", cx), format!("({three} \"pr\" 3)"));
    // The other tabs of a pane, closed from the file's.
    run("workspace.prev_tab", cx);
    assert_eq!(tab_titles(&ws, cx), ["a.txt", "pr"]);
    run("workspace.close_other_tabs", cx);
    assert_eq!(tab_titles(&ws, cx), ["a.txt"]);
    assert_eq!(eval("(car gone)", cx), format!("({two} \"pr\" (2 \"b\"))"));
    assert_eq!(eval("(length gone)", cx), "3");

    // A tab has nothing to write, and is no file.
    let four = eval("(open-panel-tab 'pr 4 :title \"Four\")", cx);
    run("workspace.save", cx);
    assert_eq!(
        message(&ws, cx),
        "Four is a panel's tab, with nothing to be written"
    );
    assert_eq!(eval("(current-file)", cx), "nil");

    // Running the init file again leaves the tab open, with its value. Its
    // panel defined anew draws it.
    cx.update(|_, cx| {
        crate::script::run_init(&project.path("config/again.mlisp"), cx);
    });
    cx.run_until_parked();
    assert_eq!(tab_titles(&ws, cx), ["a.txt", "Four"]);
    cx.simulate_click(point(px(width / 2.), px(TITLE + 120.)), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(eval("clicked", cx), "4");
    // The hooks were forgotten with the rest.
    assert!(eval("gone", cx).contains("gone"));

    // A panel that is not defined again leaves its tab saying so, and the
    // tab can still be closed.
    cx.update(|_, cx| {
        crate::script::run_init(&project.path("config/none.mlisp"), cx);
    });
    cx.run_until_parked();
    assert_eq!(tab_titles(&ws, cx), ["a.txt", "Four"]);
    assert_eq!(
        eval("(map (fn (tab) (get tab :arg)) (panel-tabs))", cx),
        "(4)"
    );
    assert!(eval("(open-panel-tab 'pr 4)", cx).contains("is not a panel"));
    assert_eq!(eval(&format!("(close-panel-tab {four})"), cx), "true");
    assert_eq!(tab_titles(&ws, cx), ["a.txt"]);
}

#[gpui::test]
fn panels_open_the_command_line(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "abc\n"), ("b.txt", "xyz\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let eval = |source: &str, cx: &mut VisualTestContext| eval_here(&ws, source, cx);
    let keys = |keys: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
    };
    // The `:` line as a status bar of one's own is told it.
    let line = |cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            let vars = ws.bar_vars(cx);
            let get = |name| {
                vars.iter()
                    .find(|(var, _)| *var == name)
                    .map_or("nil".to_string(), |(_, value)| value.to_string())
            };
            (get("cmdline"), get("mode"))
        })
    };
    let path = |cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            ws.active_editor()
                .and_then(|editor| editor.read(cx).path.clone())
        })
    };

    eval("(def pressed 0)", cx);
    eval(
        r#"(defpanel 'pr :at 'tab
             (fn (panel) (col (text (str "PR " (get panel :arg))))))"#,
        cx,
    );
    eval(
        r#"(defcommand "user.press" "Count the keys"
             (fn () (set! pressed (+ pressed 1))))"#,
        cx,
    );
    eval(r#"(bind 'pr "x" "user.press")"#, cx);
    let one = eval("(open-panel-tab 'pr 1)", cx);

    // `:` in a panel's tab opens the workspace's line, which the status
    // bar shows, and which has the keyboard until it is done.
    keys(":", cx);
    assert_eq!(line(cx), (r#"":""#.into(), "command".into()));
    cx.simulate_input("ab");
    keys("left", cx);
    assert_eq!(line(cx).0, r#"":ab""#);
    assert_eq!(eval("pressed", cx), "0");
    // Escape puts it away, and the tab has the keys again.
    keys("escape", cx);
    assert_eq!(line(cx).0, "nil");
    keys("x", cx);
    assert_eq!(eval("pressed", cx), "1");
    // So does backspace on an empty line.
    keys(": backspace x", cx);
    assert_eq!(line(cx).0, "nil");
    assert_eq!(eval("pressed", cx), "2");
    // A command acts on the pane being edited: `:e` opens a file there,
    // which then has the keys, beside the tab. `Tab` completes its name
    // from the project.
    keys(":", cx);
    cx.simulate_input("e b.");
    keys("tab", cx);
    assert_eq!(line(cx).0, r#"":e b.txt""#);
    keys("enter", cx);
    assert_eq!(line(cx).0, "nil");
    assert_eq!(path(cx), Some(project.path("b.txt")));
    keys("x", cx);
    assert_eq!(text(&ws, cx), "yz\n");
    assert_eq!(eval("pressed", cx), "2");
    assert_eq!(
        eval("(map (fn (tab) (get tab :id)) (panel-tabs))", cx),
        format!("({one})")
    );
    // `:q` in the panel's tab closes it, and only it.
    eval("(run \"workspace.prev_tab\")", cx);
    assert_eq!(eval("(get (panel-tab) :id)", cx), one);
    keys(": q enter", cx);
    assert_eq!(eval("(panel-tabs)", cx), "nil");
    let open = |name: &str, cx: &mut VisualTestContext| {
        let path = project.path(name);
        ws.read_with(cx, |ws, cx| ws.find_editor(&path, cx).is_some())
    };
    assert!(open("a.txt", cx) && open("b.txt", cx));
    assert!(path(cx).is_some());

    // An input of the panel keeps the `:` it types.
    eval("(def typed nil)", cx);
    eval(
        r#"(defpanel 'ask :at 'tab
             (fn (panel)
               (col :width 'full
                 (input 'answer :on-change (fn (text) (set! typed text))))))"#,
        cx,
    );
    eval("(open-panel-tab 'ask)", cx);
    keys("a : b", cx);
    assert_eq!(eval("typed", cx), "\"a:b\"");
    assert_eq!(line(cx).0, "nil");
    // The table every panel shares is no name for one.
    assert!(
        eval("(defpanel 'panel :at 'tab (fn (panel) (col)))", cx).contains("no name for a panel")
    );

    // A screen in place of the editor has the line too, and has the keys
    // back after it. What is typed there acts on the tab being edited.
    eval(
        r#"(defpanel 'screen :at 'full
             (fn (panel) (col (text "screen"))))"#,
        cx,
    );
    eval(r#"(bind 'screen "x" "user.press")"#, cx);
    eval("(run \"workspace.prev_tab\")", cx);
    eval("(focus-panel 'screen)", cx);
    keys(":", cx);
    cx.simulate_input("eval (set! pressed 10)");
    keys("enter", cx);
    assert_eq!(line(cx).0, "nil");
    assert_eq!(eval("pressed", cx), "10");
    keys("x", cx);
    assert_eq!(eval("pressed", cx), "11");
    assert_eq!(eval("(panel-focused? 'screen)", cx), "true");
}

#[gpui::test]
fn panels_take_the_keyboard(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "abcdef\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    // Type `:eval <source>` on one line, and read the status bar.
    let eval = |source: &str, cx: &mut VisualTestContext| {
        let source = source.split_whitespace().collect::<Vec<_>>().join(" ");
        cx.simulate_keystrokes(":");
        cx.simulate_input(&format!("eval {source}"));
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        ws.read_with(cx, |ws, _| ws.message.clone().unwrap_or_default())
    };

    // A screen in place of the editor, with keys of its own: which table
    // they are looked up in is the program's to say, key by key.
    lisp("(def log nil) (def deep false)", cx);
    eval(
        r#"(defpanel 'screen :at 'full
             :contexts (fn () (if deep '(screen.deep screen) '(screen)))
             (fn (panel)
               (col :width 'full :height 'full
                 (text (if (get panel :focused) "here" "away")))))"#,
        cx,
    );
    eval(
        r#"(do (defn note (name)
                 (defcommand (str "user." name) (str "Note " name)
                   (fn () (set! log (cons name log)))))
               (map note '("a" "b" "gg" "dive"))
               (defcommand "user.leave" "Put the screen away"
                 (fn () (hide-panel 'screen)))
               (defcommand "user.enter" "Put the screen up"
                 (fn () (focus-panel 'screen)))
               (bind 'screen "a" "user.a")
               (bind 'screen "gg" "user.gg")
               (bind 'screen "d" "user.dive")
               (bind 'screen "q" "user.leave")
               (bind 'screen.deep "a" "user.b")
               (bind 'normal "<Space>s" "user.enter"))"#,
        cx,
    );
    assert_eq!(lisp("(panel-shown? 'screen)", cx), "false");
    cx.simulate_keystrokes("space s");
    cx.run_until_parked();
    assert!(shown("screen", cx));
    // The keys are the panel's now, not the editor's.
    cx.simulate_keystrokes("a x g g");
    cx.run_until_parked();
    assert_eq!(lisp("log", cx), r#"("gg" "a")"#);
    assert_eq!(text(&ws, cx), "abcdef\n");
    // A table named first is asked first; what it does not know, the
    // next one may.
    lisp("(set! deep true)", cx);
    cx.simulate_keystrokes("a g g");
    cx.run_until_parked();
    assert_eq!(lisp("log", cx), r#"("gg" "b" "gg" "a")"#);
    // Put away, it gives the keyboard back to the editor.
    cx.simulate_keystrokes("q");
    cx.run_until_parked();
    assert!(!shown("screen", cx));
    cx.simulate_keystrokes("x");
    assert_eq!(text(&ws, cx), "bcdef\n");

    // A popup with an input: the keyboard goes to the input, what is
    // typed is the program's to hear of, and enter hands it over.
    lisp("(def typed nil) (def sent nil)", cx);
    eval(
        r#"(defpanel 'ask :at 'popup :width 300
             (fn (panel)
               (col :width 'full
                 (input 'answer :placeholder "Say"
                        :on-change (fn (text) (set! typed text))
                        :on-submit (fn (text)
                                     (set! sent text)
                                     (hide-panel 'ask))))))"#,
        cx,
    );
    eval(
        r#"(do (defcommand "user.ask" "Ask" (fn () (focus-panel 'ask)))
               (defcommand "user.up" "Note up" (fn () (set! log 'up)))
               (bind 'ask "<Up>" "user.up")
               (bind 'normal "<Space>a" "user.ask"))"#,
        cx,
    );
    cx.simulate_keystrokes("space a");
    cx.run_until_parked();
    cx.simulate_input("hello");
    cx.run_until_parked();
    assert_eq!(lisp("typed", cx), "\"hello\"");
    assert_eq!(text(&ws, cx), "bcdef\n");
    // A key of the panel's table is the panel's even while typing.
    cx.simulate_keystrokes("up");
    cx.run_until_parked();
    assert_eq!(lisp("log", cx), "up");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(lisp("sent", cx), "\"hello\"");
    assert!(!shown("ask", cx));
    cx.simulate_keystrokes("x");
    assert_eq!(text(&ws, cx), "cdef\n");

    // A program reads what is in an input, and puts text there.
    lisp(
        r#"(do (defcommand "user.read" "Note what is typed"
                 (fn () (set! log (input-text 'ask 'answer))))
               (defcommand "user.fill" "Type for the user"
                 (fn () (set-input 'ask 'answer "bye")))
               (bind 'ask "<C-r>" "user.read")
               (bind 'ask "<C-f>" "user.fill"))"#,
        cx,
    );
    cx.simulate_keystrokes("space a");
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-r");
    cx.run_until_parked();
    assert_eq!(lisp("log", cx), "\"hello\"");
    // What a program puts there is not typing: it is not told of it.
    cx.simulate_keystrokes("ctrl-f");
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-r");
    cx.run_until_parked();
    assert_eq!(lisp("(list log typed)", cx), r#"("bye" "hello")"#);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(lisp("sent", cx), "\"bye\"");
}

#[gpui::test]
fn programs_follow_the_keys_being_typed(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "abc def\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let error = |source: &str, cx: &mut VisualTestContext| {
        cx.update(|_, cx| crate::script::eval(source, cx).unwrap_err().to_string())
    };
    let wait = |milliseconds: u64, cx: &mut VisualTestContext| {
        cx.executor()
            .advance_clock(Duration::from_millis(milliseconds));
        cx.run_until_parked();
    };

    // The keys that can follow others: a command with what it says of
    // itself, the start of longer bindings, keys that stand for keys.
    lisp(
        r#"(do (defcommand "user.find" "Find something" (fn () (set! found (+ found 1))))
               (def found 0)
               (unbind 'normal "<Space>q")
               (unbind 'normal "<Space>w")
               (unbind '(normal visual) "<Space>a")
               (unbind '(normal visual) "<Space>.")
               (unbind 'normal "<Space>s")
               (unbind 'normal "<Space>ci")
               (unbind 'normal "<Space>co")
               (unbind 'normal "<Space>cu")
               (unbind 'normal "<Space>cd")
               (unbind 'normal "<Space>cm")
               (unbind 'normal "<Space>cp")
               (unbind 'normal "<Space>cr")
               (unbind 'normal "<Space>ck")
               (unbind 'normal "<Space>ch")
               (unbind '(normal visual) "<Space>cs")
               (unbind 'normal "<Space>l")
               (unbind '(normal visual) "<Space>=")
               (unbind 'normal "<Space>r")
               (unbind 'normal "<Space>m")
               (unbind 'normal "<Space>t")
               (bind 'normal "<Space>f" "user.find")
               (bind 'normal "<Space>gg" "user.find")
               (bind-keys 'normal "<Space>y" "y$"))"#,
        cx,
    );
    assert_eq!(
        lisp(r#"(bindings 'normal "<space>")"#, cx),
        "((:key \"f\" :keys \"<Space>f\" :command \"user.find\" \
           :description \"Find something\" :to nil :prefix false) \
          (:key \"g\" :keys \"<Space>g\" :command nil \
           :description nil :to nil :prefix true) \
          (:key \"y\" :keys \"<Space>y\" :command nil \
           :description nil :to \"y$\" :prefix false))"
    );
    // The engine's own commands go by their names alone. In the order of
    // their notation.
    assert_eq!(
        lisp(
            r#"(map (fn (next) (list (get next :key) (get next :command)))
                    (bindings 'normal "z"))"#,
            cx
        ),
        r#"(("-" "view.bottom") ("." "view.center") ("<CR>" "view.top") ("M" "fold.close_all") ("R" "fold.open_all") ("a" "fold.toggle") ("b" "view.bottom") ("c" "fold.close") ("o" "fold.open") ("t" "view.top") ("z" "view.center"))"#
    );
    // With no keys, the first key of every binding.
    assert_eq!(
        lisp(
            r#"(get (car (filter (fn (next) (= (get next :key) "<Space>")) (bindings 'normal)))
                    :prefix)"#,
            cx
        ),
        "true"
    );
    assert_eq!(lisp(r#"(bindings 'normal "q")"#, cx), "nil");
    assert_eq!(lisp(r#"(bindings 'normal "<Space>f")"#, cx), "nil");
    assert_eq!(
        error("(bindings 'app)", cx),
        "1:1: the shortcuts in app are the window system's, and cannot be listed"
    );
    assert!(error("(bindings 'nomal)", cx).starts_with("1:1: nomal is neither a mode"));

    // A program is told what a half-typed command waits for, and when it
    // waits no more.
    lisp(
        "(do (def seen nil)
             (add-hook 'keys-pending (fn (pending) (set! seen (cons pending seen)))))",
        cx,
    );
    cx.simulate_keystrokes("space");
    cx.run_until_parked();
    assert_eq!(
        lisp("seen", cx),
        r#"((:tables ("normal") :keys "<Space>" :typed "<Space>" :awaiting nil))"#
    );
    cx.simulate_keystrokes("g");
    cx.run_until_parked();
    assert_eq!(
        lisp("(car seen)", cx),
        r#"(:tables ("normal") :keys "<Space>g" :typed "<Space>g" :awaiting nil)"#
    );
    cx.simulate_keystrokes("g");
    cx.run_until_parked();
    assert_eq!(
        lisp("(list (car seen) (length seen) found)", cx),
        "(nil 3 1)"
    );
    // A key that is a command by itself is nothing to wait for.
    cx.simulate_keystrokes("l h");
    cx.run_until_parked();
    assert_eq!(lisp("(length seen)", cx), "3");

    // After an operator any motion can follow; some keys are taken as
    // they are.
    lisp("(set! seen nil)", cx);
    cx.simulate_keystrokes("d");
    cx.run_until_parked();
    assert_eq!(
        lisp("(car seen)", cx),
        r#"(:tables ("operator") :keys "" :typed "d" :awaiting nil)"#
    );
    cx.simulate_keystrokes("i");
    cx.run_until_parked();
    assert_eq!(
        lisp("(car seen)", cx),
        r#"(:tables ("operator") :keys "" :typed "di" :awaiting text-object)"#
    );
    cx.simulate_keystrokes("w");
    cx.run_until_parked();
    assert_eq!(lisp("(list (car seen) (length seen))", cx), "(nil 3)");
    assert_eq!(text(&ws, cx), " def\n");

    // The wait for a longer binding ends by itself, unless it is told not
    // to, or to take another time over it.
    lisp("(set! seen nil)", cx);
    cx.simulate_keystrokes("space");
    wait(999, cx);
    assert_eq!(lisp("(length seen)", cx), "1");
    assert_eq!(cursor(&ws, cx), (1, 1));
    wait(1, cx);
    assert_eq!(lisp("(list (car seen) (length seen))", cx), "(nil 2)");
    assert_eq!(cursor(&ws, cx), (1, 2));

    lisp("(set-option 'key-timeout nil)", cx);
    cx.simulate_keystrokes("space");
    wait(60_000, cx);
    assert_eq!(lisp("(get (car seen) :keys)", cx), "\"<Space>\"");
    assert_eq!(cursor(&ws, cx), (1, 2));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(lisp("(list (car seen) (length seen))", cx), "(nil 4)");
    assert_eq!(cursor(&ws, cx), (1, 2));

    lisp("(set-option 'key-timeout 50)", cx);
    cx.simulate_keystrokes("space");
    wait(50, cx);
    assert_eq!(cursor(&ws, cx), (1, 3));
    assert_eq!(
        error("(set-option 'key-timeout -1)", cx),
        "1:1: -1 is no time to wait, in milliseconds"
    );
    lisp("(set-option 'key-timeout 1000)", cx);

    // A function is called later, unless that is called off first.
    lisp(
        "(do (def fired nil)
             (def slow (after 200 (fn () (set! fired (cons 'slow fired)))))
             (def quick (after 100 (fn () (set! fired (cons 'quick fired))))))",
        cx,
    );
    wait(150, cx);
    assert_eq!(lisp("fired", cx), "(quick)");
    assert_eq!(
        lisp("(list (cancel slow) (cancel slow))", cx),
        "(true false)"
    );
    assert_eq!(
        lisp("(list (cancel quick) (cancel nil))", cx),
        "(false false)"
    );
    wait(500, cx);
    assert_eq!(lisp("fired", cx), "(quick)");
    assert_eq!(
        error("(after -1 (fn () 1))", cx),
        "1:1: -1 is no time to wait, in milliseconds"
    );
    assert_eq!(error("(after 10 5)", cx), "1:1: expected a function, got 5");

    // Together: the keys that can come next, shown once the user has
    // hesitated, and put away when the command is done with.
    lisp(
        r#"(do (def hints nil)
               (def hint-timer nil)
               (defpanel 'hints :at 'bottom
                 (fn (panel)
                   (col (map (fn (next) (text (get next :keys))) hints))))
               (add-hook 'keys-pending
                 (fn (pending)
                   (cancel hint-timer)
                   (hide-panel 'hints)
                   (when (and pending (not (= (get pending :keys) "")))
                     (set! hint-timer
                       (after 300
                         (fn ()
                           (set! hints (bindings (car (get pending :tables))
                                                 (get pending :keys)))
                           (show-panel 'hints))))))))"#,
        cx,
    );
    cx.simulate_keystrokes("space");
    wait(299, cx);
    assert!(!shown("hints", cx));
    wait(1, cx);
    assert!(shown("hints", cx));
    assert_eq!(
        lisp("(map (fn (next) (get next :keys)) hints)", cx),
        r#"("<Space>f" "<Space>g" "<Space>y")"#
    );
    // The keyboard is still the editor's.
    cx.simulate_keystrokes("f");
    cx.run_until_parked();
    assert!(!shown("hints", cx));
    assert_eq!(lisp("found", cx), "2");
    // Typed without hesitating, nothing is shown at all.
    cx.simulate_keystrokes("space f");
    wait(500, cx);
    assert!(!shown("hints", cx));
    assert_eq!(lisp("found", cx), "3");
    // Escape is the editor's while they are up: it abandons the command,
    // and with that they go.
    cx.simulate_keystrokes("space");
    wait(300, cx);
    assert!(shown("hints", cx));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!shown("hints", cx));
    assert_eq!(lisp("(car seen)", cx), "nil");
    wait(500, cx);
    assert!(!shown("hints", cx));

    // A panel's keys are followed as an editor's are: in its tables.
    lisp("(set! seen nil)", cx);
    cx.simulate_keystrokes(":");
    cx.simulate_input(
        "eval (do (defpanel 'screen :at 'full \
           :contexts '(screen.deep elsewhere screen) \
           (fn (panel) (text \"screen\"))) \
         (bind 'screen \"gg\" \"user.find\") \
         (bind 'screen.deep \"gd\" \"user.find\") \
         (focus-panel 'screen))",
    );
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(shown("screen", cx));
    cx.simulate_keystrokes("g");
    cx.run_until_parked();
    // Last, the table every panel shares (`:` is bound there).
    assert_eq!(
        lisp("(car seen)", cx),
        r#"(:tables ("screen.deep" "screen" "panel") :keys "g" :typed "g" :awaiting nil)"#
    );
    assert_eq!(
        lisp(
            r#"(map (fn (table) (map (fn (next) (get next :keys)) (bindings table "g")))
                    (get (car seen) :tables))"#,
            cx
        ),
        r#"(("gd") ("gg") nil)"#
    );
    cx.simulate_keystrokes("g");
    cx.run_until_parked();
    assert_eq!(
        lisp("(list (car seen) (length seen) found)", cx),
        "(nil 2 4)"
    );
    // A key that is no binding ends the wait too.
    cx.simulate_keystrokes("g x");
    cx.run_until_parked();
    assert_eq!(
        lisp("(list (car seen) (length seen) found)", cx),
        "(nil 4 4)"
    );

    // Running the init file again calls off what was to be called: had
    // it been called, it would have found the name defined anew.
    lisp("(after 100 (fn () (set! fired 'late)))", cx);
    cx.update(|_, cx| crate::script::run_init(&project.path("nope.mlisp"), cx));
    lisp("(def fired 'forgotten)", cx);
    wait(500, cx);
    assert_eq!(lisp("fired", cx), "forgotten");
}

/// `use` runs a plugin's entry file where the init file says so, keeps
/// what went wrong in each to itself, and knows them all afterwards.
#[gpui::test]
fn plugins_are_used_from_directories(cx: &mut TestAppContext) {
    let project = Project::new(&[
        (
            "config/init.mlisp",
            "(def plain-loads 0)\n\
             (def configs 0)\n\
             (def width nil)\n\
             (use \"plugins/harpoon\" :config (fn () (set! width harpoon/width)))\n\
             (use \"plugins/med-plain\" :config (fn () (set! configs (+ configs 1))))\n\
             (use \"plugins/broken\")\n\
             (use \"plugins/clash\")\n\
             (use \"plugins/off\" :disabled true :config (fn () (set! width 'off)))\n\
             (use \"plugins/nowhere\")\n\
             (use \"gh:someone/med-zen\" :ref \"v1\")\n\
             (use \"plugins/med-plain\" :config (fn () (set! configs (+ configs 1))))\n\
             (use \"plugins/mono\" :path \"zen\" :entry \"zen.mlisp\")\n\
             (use \"plugins/loop\")\n\
             (use \"plugins/badhead\")\n\
             (use \"plugins/cfg\" :config (fn () (car 5)))\n\
             (def after 'ran)\n",
        ),
        (
            "config/plugins/harpoon/init.mlisp",
            "(module harpoon :description \"Marks files\" :export (width))\n\
             (def width 80)\n\
             (use \"../inner\")\n",
        ),
        ("config/plugins/inner/init.mlisp", "(def inner-ran true)\n"),
        (
            "config/plugins/med-plain/init.mlisp",
            "(set! plain-loads (+ plain-loads 1))\n",
        ),
        (
            "config/plugins/broken/init.mlisp",
            "(module broken)\n(car 5)\n",
        ),
        ("config/plugins/clash/init.mlisp", "(module harpoon)\n"),
        ("config/plugins/off/init.mlisp", "(def off-ran true)\n"),
        ("config/plugins/mono/zen/zen.mlisp", "(module monozen)\n"),
        (
            "config/plugins/loop/init.mlisp",
            "(module loop)\n(use \".\")\n",
        ),
        (
            "config/plugins/badhead/init.mlisp",
            "(module m :colour \"red\")\n(def header-ran true)\n",
        ),
        ("config/plugins/cfg/init.mlisp", "(def cfg-ran true)\n"),
    ]);
    let init = project.path("config/init.mlisp");
    cx.update(|cx| {
        crate::init(cx);
        cx.global_mut::<crate::Settings>().lsp = false;
        assert!(crate::script::run_init(&init, cx));
    });
    let lisp = |source: &str, cx: &mut TestAppContext| {
        cx.update(|cx| match crate::script::eval(source, cx) {
            Ok(value) => value.to_string(),
            Err(error) => error.to_string(),
        })
    };
    // Each went its own way, and the init file to its end.
    assert_eq!(lisp("after", cx), "ran");
    assert_eq!(lisp("width", cx), "80");
    // Used twice, it is loaded once and configured twice.
    assert_eq!(lisp("plain-loads", cx), "1");
    assert_eq!(lisp("configs", cx), "2");
    // A plugin with no module of its own is in `user`, whoever uses it.
    assert_eq!(lisp("inner-ran", cx), "true");
    assert!(lisp("off-ran", cx).contains("off-ran"), "not run");
    // What its module form says wrong, nothing in the file is run for.
    assert!(lisp("header-ran", cx).contains("header-ran"), "not run");
    assert_eq!(lisp("cfg-ran", cx), "true");
    assert_eq!(lisp("(modules)", cx), "(user harpoon broken monozen loop)");

    let plugins = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            cx.global::<crate::script::Script>()
                .plugins
                .iter()
                .map(|plugin| {
                    format!(
                        "{} {} installed={} enabled={} loaded={} error={:?} timed={}",
                        plugin.name,
                        plugin.source,
                        plugin.installed,
                        plugin.enabled,
                        plugin.loaded,
                        plugin.error,
                        plugin.load_ms.is_some(),
                    )
                })
                .collect::<Vec<_>>()
        })
    };
    let broken = project.path("config/plugins/broken/init.mlisp");
    let expected = [
        "harpoon plugins/harpoon installed=true enabled=true loaded=true error=None timed=true"
            .to_string(),
        "inner ../inner installed=true enabled=true loaded=true error=None timed=true".to_string(),
        "plain plugins/med-plain installed=true enabled=true loaded=true error=None timed=true"
            .to_string(),
        format!(
            "broken plugins/broken installed=true enabled=true loaded=false error={:?} timed=true",
            Some(format!("{}:2:1: expected a list, got 5", broken.display()))
        ),
        format!(
            "harpoon plugins/clash installed=true enabled=true loaded=false error={:?} timed=false",
            Some("plugins/clash: there is a plugin called harpoon already, plugins/harpoon")
        ),
        "off plugins/off installed=true enabled=false loaded=false error=None timed=false"
            .to_string(),
        "nowhere plugins/nowhere installed=false enabled=true loaded=false error=None timed=false"
            .to_string(),
        "zen gh:someone/med-zen installed=false enabled=true loaded=false error=None timed=false"
            .to_string(),
        "monozen plugins/mono installed=true enabled=true loaded=true error=None timed=true"
            .to_string(),
        // One that uses itself goes wrong, rather than round and round.
        format!(
            "loop plugins/loop installed=true enabled=true loaded=false error={:?} timed=true",
            Some(format!(
                "{}:2:1: use: . is being loaded already",
                project.path("config/plugins/loop/init.mlisp").display()
            ))
        ),
        format!(
            "badhead plugins/badhead installed=true enabled=true loaded=false error={:?} timed=false",
            Some(format!(
                "{}: module: :colour is not an option (export description requires med)",
                project.path("config/plugins/badhead/init.mlisp").display()
            ))
        ),
        // What goes wrong in :config is the plugin's; it is loaded all the same.
        format!(
            "cfg plugins/cfg installed=true enabled=true loaded=true error={:?} timed=true",
            Some(format!(
                "cfg :config: {}:15:35: expected a list, got 5",
                init.display()
            ))
        ),
    ];
    assert_eq!(plugins(cx), expected);
    assert_eq!(
        lisp("(car (plugins))", cx),
        "(:name \"harpoon\" :source \"plugins/harpoon\" :ref nil :sha nil :installed true \
         :enabled true :loaded true :put-off false :error nil :load-ms 0)"
            .replace(
                ":load-ms 0",
                &format!(":load-ms {}", lisp("(nth 19 (car (plugins)))", cx))
            )
    );
    assert_eq!(lisp("(nth 5 (nth 7 (plugins)))", cx), "\"v1\"");

    // Run again, the init file uses each as it did, and no more.
    cx.update(|cx| assert!(crate::script::run_init(&init, cx)));
    assert_eq!(plugins(cx), expected);
    assert_eq!(lisp("plain-loads", cx), "1");
}

/// Run git in `dir`, which must work.
fn git_in(dir: &std::path::Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

/// A repository at `dir` for plugins to be installed from, with `files`
/// in its first commit.
fn plugin_repo(dir: &std::path::Path, files: &[(&str, &str)]) {
    fs::create_dir_all(dir).unwrap();
    git_in(dir, &["init", "-q", "-b", "main"]);
    git_in(dir, &["config", "user.name", "Test"]);
    git_in(dir, &["config", "user.email", "test@example.invalid"]);
    git_in(dir, &["config", "commit.gpgsign", "false"]);
    commit_files(dir, files, "first");
}

/// Write `files` in the repository at `dir`, and commit them.
fn commit_files(dir: &std::path::Path, files: &[(&str, &str)], message: &str) -> String {
    for (name, text) in files {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    git_in(dir, &["add", "-A"]);
    git_in(dir, &["commit", "-q", "-m", message]);
    git_in(dir, &["rev-parse", "HEAD"])
}

/// `plugin.install` lists what it would install, installs that with `!`
/// and writes it in the lockfile; `use` then loads the plugin from there,
/// at that commit, with no git at all.
#[gpui::test]
fn plugins_are_installed_from_repositories(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        (
            "config/init.mlisp",
            "(def width nil)\n\
             (use \"gh:someone/med-zen\" :ref \"v1\" :config (fn () (set! width zen/width)))\n\
             (use \"gh:someone/plugins\" :path \"rss\")\n",
        ),
    ]);
    let zen = project.path("remotes/someone/med-zen.git");
    plugin_repo(
        &zen,
        &[(
            "init.mlisp",
            "(module zen :export (width))\n(def width 80)\n",
        )],
    );
    git_in(&zen, &["tag", "v1"]);
    let v1 = git_in(&zen, &["rev-parse", "v1"]);
    commit_files(
        &zen,
        &[(
            "init.mlisp",
            "(module zen :export (width))\n(def width 100)\n",
        )],
        "wider",
    );
    let plugins_repo = project.path("remotes/someone/plugins.git");
    plugin_repo(&plugins_repo, &[("rss/init.mlisp", "(def rss-ran true)\n")]);
    let rss = git_in(&plugins_repo, &["rev-parse", "HEAD"]);

    let init = project.path("config/init.mlisp");
    let lockfile = project.path("config/plugins.lock");
    let store = project.path("state/plugins");
    let (ws, cx) = open_window(false, &[], &project, &["a.txt"], cx);
    cx.update(|_, cx| {
        cx.global_mut::<crate::Settings>().plugins_dir = Some(store.clone());
        cx.set_global(crate::plugins::GitHub(format!(
            "file://{}",
            project.path("remotes").display()
        )));
        assert!(crate::script::run_init(&init, cx));
    });
    let said = |cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, _| {
            ws.message.clone().unwrap_or_default().to_string()
        })
    };
    let run = |line: &str, cx: &mut VisualTestContext| {
        let (command, arg) = line.split_once(' ').unwrap_or((line, ""));
        let (name, bang) = match command.strip_suffix('!') {
            Some(name) => (name, true),
            None => (command, false),
        };
        let args = crate::commands::Args {
            bang,
            arg: arg.to_string(),
            ..Default::default()
        };
        ws.update_in(cx, |ws, window, cx| ws.run_command(name, &args, window, cx));
        cx.run_until_parked();
    };
    let installed = |cx: &mut VisualTestContext| {
        lisp(
            "(map (fn (p) (list (get p :name) (get p :installed) (get p :loaded))) (plugins))",
            cx,
        )
    };
    assert_eq!(
        installed(cx),
        r#"(("zen" false false) ("rss" false false))"#
    );
    assert_eq!(
        cx.update(|_, cx| crate::script::take_message(cx))
            .as_deref(),
        Some("gh:someone/plugins is not installed: :plugin.install")
    );

    // Listed first, with the commits; nothing is installed yet.
    run("plugin.install", cx);
    let listed = text(&ws, cx);
    assert!(
        listed.contains(&format!("zen\n  gh:someone/med-zen\n  v1 at {v1}")),
        "{listed}"
    );
    assert!(
        listed.contains(&format!(
            "rss\n  gh:someone/plugins :path rss\n  the default branch at {rss}"
        )),
        "{listed}"
    );
    assert!(said(cx).contains(":plugin.install!"), "{}", said(cx));
    assert!(!lockfile.exists());
    assert!(!store.join("github.com/someone/med-zen/worktrees").exists());

    // Once something is listed, what was not is not installed unseen.
    run("plugin.install zen", cx);
    assert!(!text(&ws, cx).contains("rss"), "{}", text(&ws, cx));
    run("plugin.install!", cx);
    assert_eq!(
        said(cx),
        "Installed zen; gh:someone/plugins was not listed: :plugin.install to list it first; \
         gh:someone/plugins is not installed: :plugin.install"
    );
    run("plugin.install", cx);
    assert!(text(&ws, cx).contains(&rss), "{}", text(&ws, cx));

    // What was listed is installed, even if the branch has moved since.
    let moved = commit_files(
        &plugins_repo,
        &[("rss/init.mlisp", "(def rss-ran 'moved)\n")],
        "moved",
    );
    run("plugin.install!", cx);
    assert_eq!(said(cx), "Installed rss");
    let lock = fs::read_to_string(&lockfile).unwrap();
    assert!(lock.contains(&format!("\"sha\": \"{v1}\"")), "{lock}");
    assert!(lock.contains(&format!("\"sha\": \"{rss}\"")), "{lock}");
    assert!(!lock.contains(&moved), "{lock}");
    assert_eq!(installed(cx), r#"(("zen" true true) ("rss" true true))"#);
    assert_eq!(lisp("width", cx), "80");
    assert_eq!(lisp("rss-ran", cx), "true");
    assert_eq!(lisp("(get (car (plugins)) :sha)", cx), format!("\"{v1}\""));
    assert!(
        store
            .join(format!(
                "github.com/someone/med-zen/worktrees/{v1}/init.mlisp"
            ))
            .is_file()
    );
    run("plugin.install", cx);
    assert_eq!(said(cx), "Every plugin from a repository is installed");
    run("plugin.install!", cx);
    assert_eq!(said(cx), "Every plugin from a repository is installed");

    // On another computer, with the lockfile but no checkout: installed
    // as it says, with nothing to look at first.
    fs::remove_dir_all(store.join("github.com/someone/med-zen/worktrees")).unwrap();
    cx.update(|_, cx| crate::script::run_init(&init, cx));
    assert_eq!(
        cx.update(|_, cx| crate::script::take_message(cx)),
        Some(format!(
            "gh:someone/med-zen is installed at {}, but not on this computer: :plugin.sync",
            &v1[..12]
        ))
    );
    assert_eq!(installed(cx), r#"(("zen" false false) ("rss" true true))"#);
    run("plugin.install zen", cx);
    assert_eq!(said(cx), "Installed zen");
    assert_eq!(lisp("width", cx), "80");

    // Asked for another ref, it stays at what is installed, and says so.
    fs::write(
        &init,
        "(def width nil)\n\
         (use \"gh:someone/med-zen\" :config (fn () (set! width zen/width)))\n",
    )
    .unwrap();
    cx.update(|_, cx| crate::script::run_init(&init, cx));
    assert_eq!(
        cx.update(|_, cx| crate::script::take_message(cx)),
        Some(format!(
            "gh:someone/med-zen: use asks for the default branch, but v1 ({}) is installed: :plugin.sync to change it",
            &v1[..12]
        ))
    );
    assert_eq!(lisp("width", cx), "80");
    run("plugin.install!", cx);
    assert_eq!(said(cx), "Installed zen");
    assert_eq!(lisp("width", cx), "100");
    // The other plugin stays in the lockfile.
    let lock = fs::read_to_string(&lockfile).unwrap();
    assert!(lock.contains(&format!("\"sha\": \"{rss}\"")), "{lock}");
    assert!(!lock.contains(&v1), "{lock}");

    run("plugin.install nope", cx);
    assert_eq!(said(cx), "The init file uses no plugin nope");
    run("plugin.install zen", cx);
    assert_eq!(said(cx), "zen is installed");
}

/// A window whose init file is `config/init.mlisp`, with plugins from
/// `gh:` taken from `remotes/` and kept in `state/plugins`.
fn plugin_window<'a>(
    project: &Project,
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    let (ws, cx) = open_window(false, &[], project, &["a.txt"], cx);
    let init = project.path("config/init.mlisp");
    let store = project.path("state/plugins");
    let remotes = format!("file://{}", project.path("remotes").display());
    cx.update(|_, cx| {
        cx.global_mut::<crate::Settings>().plugins_dir = Some(store);
        cx.set_global(crate::plugins::GitHub(remotes));
        assert!(crate::script::run_init(&init, cx));
        // That they are not installed yet.
        crate::script::take_message(cx);
    });
    (ws, cx)
}

/// Run a command line, as `plugin.update! zen`, and wait for it.
fn run_line(ws: &Entity<Workspace>, line: &str, cx: &mut VisualTestContext) -> String {
    let (command, arg) = line.split_once(' ').unwrap_or((line, ""));
    let (name, bang) = match command.strip_suffix('!') {
        Some(name) => (name, true),
        None => (command, false),
    };
    let args = crate::commands::Args {
        bang,
        arg: arg.to_string(),
        ..Default::default()
    };
    ws.update_in(cx, |ws, window, cx| ws.run_command(name, &args, window, cx));
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| {
        ws.message.clone().unwrap_or_default().to_string()
    })
}

/// `med plugin …` and `med doctor`: what is listed is asked about, and
/// what was listed is what is installed or changed to.
#[gpui::test]
fn plugins_from_the_shell(cx: &mut TestAppContext) {
    use crate::plugins::shell;
    let project = Project::new(&[
        ("a.txt", "a\n"),
        (
            "config/init.mlisp",
            "(def width nil)\n\
             (use \"gh:someone/med-zen\" :config (fn () (set! width zen/width)))\n",
        ),
    ]);
    let zen = project.path("remotes/someone/med-zen.git");
    let zen_file = |width: u32| format!("(module zen :export (width))\n(def width {width})\n");
    plugin_repo(&zen, &[("init.mlisp", &zen_file(80))]);
    let first = git_in(&zen, &["rev-parse", "HEAD"]);
    let init = project.path("config/init.mlisp");
    let lockfile = project.path("config/plugins.lock");
    let lock = || fs::read_to_string(&lockfile).unwrap_or_default();
    let (_ws, cx) = plugin_window(&project, cx);

    cx.update(|_, cx| {
        let listed = shell::list(cx);
        assert!(listed.starts_with("zen  gh:someone/med-zen"), "{listed}");
        assert!(listed.ends_with("-  not installed"), "{listed}");
        let (report, stopped) = crate::subcommands::doctor_report(&project.0, Some(&init), cx);
        assert!(!stopped);
        assert!(
            report.contains(&format!("init file      {}\n", init.display())),
            "{report}"
        );
        assert!(
            report.contains("plugins        1 used, 1 to look at"),
            "{report}"
        );
        assert!(report.contains("\ngit            "), "{report}");

        // Listed, and nothing done when the answer is no.
        let mut asked = String::new();
        let said = shell::install(
            "",
            false,
            |text| {
                asked = text.to_string();
                false
            },
            cx,
        );
        assert_eq!(said, Ok("Nothing installed".to_string()));
        assert!(asked.contains(&format!("at {first}")), "{asked}");
        assert!(asked.contains("answer y"), "{asked}");
        assert_eq!(lock(), "");

        assert_eq!(
            shell::install("nosuch", false, |_| true, cx),
            Err("The init file uses no plugin nosuch".to_string())
        );
        assert_eq!(
            shell::install("", false, |_| true, cx),
            Ok("Installed zen".to_string())
        );
        assert!(lock().contains(&first), "{}", lock());
        assert_eq!(
            shell::install("", false, |_| unreachable!(), cx),
            Ok("Every plugin from a repository is installed".to_string())
        );
        assert!(crate::script::run_init(&init, cx));
        let listed = shell::list(cx);
        assert!(
            listed.contains(&format!("  {}  loaded", &first[..12])),
            "{listed}"
        );
        assert_eq!(shell::check(cx).1, 0);
    });

    // What was listed is what it changes to, though the branch moved
    // while the user read it.
    let wider = commit_files(&zen, &[("init.mlisp", &zen_file(100))], "make it wider");
    cx.update(|_, cx| {
        assert_eq!(
            shell::update("", false, |_| false, cx),
            Ok("Nothing changed".to_string())
        );
        let said = shell::update(
            "",
            false,
            |text| {
                assert!(text.contains("make it wider"), "{text}");
                commit_files(&zen, &[("init.mlisp", &zen_file(120))], "wider still");
                true
            },
            cx,
        );
        assert_eq!(said, Ok("Updated zen".to_string()));
        assert!(lock().contains(&wider), "{}", lock());
        // With yes, straight to the newest.
        assert_eq!(
            shell::update("", true, |_| unreachable!(), cx),
            Ok("Updated zen".to_string())
        );
        assert!(!lock().contains(&wider), "{}", lock());
    });
}

/// Installed plugins are brought in line, updated after a look at what
/// changed, rolled back, turned off and on, copied out, and taken away.
#[gpui::test]
fn installed_plugins_are_kept(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        (
            "config/init.mlisp",
            "(def width nil)\n\
             (use \"gh:someone/med-zen\" :config (fn () (set! width zen/width)))\n\
             (use \"gh:someone/med-rss\")\n",
        ),
    ]);
    let zen = project.path("remotes/someone/med-zen.git");
    let zen_file = |width: u32| format!("(module zen :export (width))\n(def width {width})\n");
    plugin_repo(&zen, &[("init.mlisp", &zen_file(80))]);
    let first = git_in(&zen, &["rev-parse", "HEAD"]);
    let rss = project.path("remotes/someone/med-rss.git");
    plugin_repo(&rss, &[("init.mlisp", "(def rss-ran true)\n")]);
    let init = project.path("config/init.mlisp");
    let lockfile = project.path("config/plugins.lock");
    let store = project.path("state/plugins");
    let (ws, cx) = plugin_window(&project, cx);
    let lock = || fs::read_to_string(&lockfile).unwrap();

    // Straight away with !, nothing is listed first.
    assert_eq!(run_line(&ws, "plugin.install!", cx), "Installed zen rss");
    assert_eq!(lisp("width", cx), "80");

    // On a computer with the lockfile but not the files.
    fs::remove_dir_all(store.join("github.com/someone/med-zen/worktrees")).unwrap();
    assert_eq!(run_line(&ws, "plugin.sync", cx), "Synced zen");
    assert_eq!(lisp("width", cx), "80");
    assert_eq!(
        run_line(&ws, "plugin.sync", cx),
        "Every plugin is as the lockfile and use say"
    );

    // What changed is listed, and nothing is changed until !.
    assert_eq!(
        run_line(&ws, "plugin.update", cx),
        "Every plugin is up to date"
    );
    let wider = commit_files(&zen, &[("init.mlisp", &zen_file(100))], "make it wider");
    assert_eq!(
        run_line(&ws, "plugin.update", cx),
        "Listed what changed: :plugin.update! to change to it"
    );
    let listed = text(&ws, cx);
    assert!(listed.contains("make it wider"), "{listed}");
    assert!(listed.contains("+(def width 100)"), "{listed}");
    assert!(listed.contains("; Up to date: rss"), "{listed}");
    assert_eq!(lisp("width", cx), "80");
    // What was listed is what it changes to, not what came since.
    commit_files(&zen, &[("init.mlisp", &zen_file(120))], "wider still");
    assert_eq!(run_line(&ws, "plugin.update!", cx), "Updated zen");
    assert_eq!(lisp("width", cx), "100");
    assert!(lock().contains(&wider), "{}", lock());

    // Back to the commit before, and no further.
    assert_eq!(run_line(&ws, "plugin.rollback", cx), "Rolled back zen");
    assert_eq!(lisp("width", cx), "80");
    assert!(lock().contains(&first), "{}", lock());
    assert_eq!(
        run_line(&ws, "plugin.rollback", cx),
        "No update to roll back: name a plugin"
    );
    assert_eq!(
        run_line(&ws, "plugin.rollback zen", cx),
        "zen has no commit to go back to"
    );

    // Off on this computer, with the init file as it was.
    assert_eq!(run_line(&ws, "plugin.disable zen", cx), "Disabled zen");
    assert_eq!(lisp("width", cx), "nil");
    assert_eq!(lisp("(get (car (plugins)) :enabled)", cx), "false");
    assert_eq!(
        run_line(&ws, "plugin.disable zen", cx),
        "zen is disabled already"
    );
    assert_eq!(run_line(&ws, "plugin.enable zen", cx), "Enabled zen");
    assert_eq!(lisp("width", cx), "80");

    // A copy to change.
    let said = run_line(&ws, "plugin.eject zen", cx);
    assert!(
        said.contains("change its use to (use \"plugins/zen\")"),
        "{said}"
    );
    assert_eq!(
        fs::read_to_string(project.path("config/plugins/zen/init.mlisp")).unwrap(),
        zen_file(80)
    );
    assert!(!project.path("config/plugins/zen/.git").exists());
    assert!(run_line(&ws, "plugin.eject zen", cx).ends_with("is there already"));

    // Taken away: only said to take out of the init file.
    let said = run_line(&ws, "plugin.remove rss", cx);
    assert!(
        said.starts_with(
            "Removed rss: take (use \"gh:someone/med-rss\") out of the init file; \
             gh:someone/med-rss is not installed: :plugin.install"
        ),
        "{said}"
    );
    assert!(!lock().contains("med-rss"), "{}", lock());
    assert!(!store.join("github.com/someone/med-rss").exists());
    assert!(fs::read_to_string(&init).unwrap().contains("med-rss"));

    // With an init file that stopped part way, what it did not use may
    // be used after all: the lockfile is kept, and only the files of
    // commits no plugin is at are deleted.
    fs::write(&init, "(def width nil)\n(car 5)\n").unwrap();
    cx.update(|_, cx| crate::script::run_init(&init, cx));
    assert_eq!(
        run_line(&ws, "plugin.clean", cx),
        "Kept the lockfile as it is: the init file did not run to its end; deleted 1 checkout"
    );
    assert!(lock().contains("med-zen"), "{}", lock());

    // No longer used: out of the lockfile, and its files deleted.
    fs::write(&init, "(def width nil)\n").unwrap();
    cx.update(|_, cx| crate::script::run_init(&init, cx));
    assert_eq!(
        run_line(&ws, "plugin.clean", cx),
        "Took zen out of the lockfile; deleted 1 checkout"
    );
    assert!(!lock().contains("med-zen"), "{}", lock());
    assert!(!store.join("github.com/someone").exists());
    assert_eq!(run_line(&ws, "plugin.clean", cx), "Nothing to clean");
}

/// What a plugin `:requires` is found when it is installed, and kept in
/// the lockfile as needed only; loading the plugin loads it first. A
/// circle of plugins that need each other is not loaded, nor is one that
/// needs a newer med.
#[gpui::test]
fn plugins_need_other_plugins(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        (
            "config/init.mlisp",
            "(def lib-configured nil)\n\
             (use \"gh:someone/med-app\")\n\
             (use \"gh:someone/med-cyca\")\n\
             (use \"gh:someone/med-newer\")\n\
             (use \"gh:someone/med-lib\" :config (fn () (set! lib-configured true)))\n",
        ),
    ]);
    let remote = |name: &str| project.path(&format!("remotes/someone/med-{name}.git"));
    plugin_repo(
        &remote("app"),
        &[(
            "init.mlisp",
            "(module app :requires (\"gh:someone/med-lib\") :export (x))\n\
             (def x (lib/y))\n",
        )],
    );
    plugin_repo(
        &remote("lib"),
        &[("init.mlisp", "(module lib :export (y))\n(defn y () 42)\n")],
    );
    plugin_repo(
        &remote("cyca"),
        &[(
            "init.mlisp",
            "(module cyca :requires (\"gh:someone/med-cycb\"))\n",
        )],
    );
    plugin_repo(
        &remote("cycb"),
        &[(
            "init.mlisp",
            "(module cycb :requires (\"gh:someone/med-cyca\"))\n",
        )],
    );
    plugin_repo(
        &remote("newer"),
        &[(
            "init.mlisp",
            "(module newer :med \">=99.0.0\")\n(def newer-ran true)\n",
        )],
    );
    let (ws, cx) = plugin_window(&project, cx);

    // Listed with what needs them.
    run_line(&ws, "plugin.install", cx);
    let listed = text(&ws, cx);
    assert!(
        listed.contains("lib\n  gh:someone/med-lib\n"),
        "named by the init file itself: {listed}"
    );
    assert!(
        listed.contains("cycb\n  gh:someone/med-cycb, which gh:someone/med-cyca needs\n"),
        "{listed}"
    );
    let said = run_line(&ws, "plugin.install!", cx);
    assert!(
        said.starts_with("Installed app cyca newer lib cycb"),
        "{said}"
    );
    let lock = fs::read_to_string(project.path("config/plugins.lock")).unwrap();
    let entry = |name: &str| {
        let from = lock.find(&format!("\"name\": \"{name}\"")).unwrap();
        lock[from..].split('}').next().unwrap().to_string()
    };
    assert!(entry("cycb").contains("\"implicit\": true"), "{lock}");
    assert!(!entry("lib").contains("implicit"), "{lock}");

    // Loaded before what needs it, and once.
    assert_eq!(lisp("app/x", cx), "42");
    assert_eq!(lisp("lib-configured", cx), "true");
    let state = |name: &str, cx: &mut VisualTestContext| {
        lisp(
            &format!(
                "(let ((p (car (filter (fn (p) (= (get p :name) \"{name}\")) (plugins))))) \
                   (list (get p :loaded) (get p :error)))"
            ),
            cx,
        )
    };
    assert_eq!(state("lib", cx), "(true nil)");
    assert_eq!(state("app", cx), "(true nil)");
    assert_eq!(
        state("cyca", cx),
        "(false \"cyca: it needs gh:someone/med-cycb, which was not loaded\")"
    );
    assert_eq!(
        state("cycb", cx),
        "(false \"cycb: it needs gh:someone/med-cyca, which is being loaded, and needs it in turn\")"
    );
    assert_eq!(
        state("newer", cx),
        format!(
            "(false \"newer: it needs med >=99.0.0, and this is {}\")",
            env!("CARGO_PKG_VERSION")
        )
    );
    assert!(
        cx.update(|_, cx| crate::script::eval("newer-ran", cx))
            .is_err()
    );
    let implicit = cx.update(|_, cx| {
        cx.global::<crate::script::Script>()
            .plugins
            .iter()
            .filter(|plugin| plugin.implicit)
            .map(|plugin| plugin.name.clone())
            .collect::<Vec<_>>()
    });
    // lib is named by the init file too, after app needed it.
    assert_eq!(implicit, ["cycb"]);
}

/// `med:` plugins are med's examples, from its repository at the tag of
/// this version: one clone, and one checkout, for all of them.
#[gpui::test]
fn med_plugins_are_installed_from_meds_repository(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        (
            "config/init.mlisp",
            "(use \"med:hello\")\n(use \"med:other\")\n",
        ),
    ]);
    let med = project.path("remotes/iceice666/med.git");
    plugin_repo(
        &med,
        &[
            (
                "examples/hello.mlisp",
                "(module hello :requires (\"med:base\") :export (x))\n(def x base/y)\n",
            ),
            (
                "examples/base.mlisp",
                "(module base :export (y))\n(def y 1)\n",
            ),
            ("examples/other.mlisp", "(module other)\n"),
            ("README.md", "med\n"),
        ],
    );
    let tag = crate::defaults::release_ref();
    git_in(&med, &["tag", &tag]);
    commit_files(
        &med,
        &[(
            "examples/base.mlisp",
            "(module base :export (y))\n(def y 2)\n",
        )],
        "after the release",
    );
    let (ws, cx) = plugin_window(&project, cx);
    run_line(&ws, "plugin.install", cx);
    let listed = text(&ws, cx);
    assert!(listed.contains("hello\n  med:hello\n"), "{listed}");
    assert!(
        listed.contains("base\n  med:base, which med:hello needs\n"),
        "{listed}"
    );
    let said = run_line(&ws, "plugin.install!", cx);
    assert!(said.starts_with("Installed hello other base"), "{said}");
    // At the tag, not the commit after it.
    assert_eq!(lisp("hello/x", cx), "1");
    let lock = fs::read_to_string(project.path("config/plugins.lock")).unwrap();
    assert_eq!(
        lock.matches(&format!("\"ref\": \"{tag}\"")).count(),
        3,
        "{lock}"
    );
    assert!(!lock.contains("\"path\""), "{lock}");
    let store = project.path("state/plugins/github.com/iceice666/med");
    let checkouts = || fs::read_dir(store.join("worktrees")).unwrap().count();
    assert_eq!(checkouts(), 1);

    // Taken away, it leaves the checkout the others are in.
    let init = project.path("config/init.mlisp");
    fs::write(&init, "(use \"med:hello\")\n").unwrap();
    run_line(&ws, "workspace.reload_init", cx);
    let said = run_line(&ws, "plugin.remove other", cx);
    assert!(said.starts_with("Removed other"), "{said}");
    assert_eq!(checkouts(), 1);
    assert_eq!(lisp("hello/x", cx), "1");

    // Copied out, it is the one file.
    let said = run_line(&ws, "plugin.eject hello", cx);
    assert!(said.ends_with("(use \"plugins/hello\")"), "{said}");
    let copied: Vec<_> = fs::read_dir(project.path("config/plugins/hello"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(copied, ["init.mlisp"]);

    // A newer med uses the examples of its own version: until they are
    // synced, the ones installed, and that is said; what they need goes
    // to the new version with them.
    let lock_path = project.path("config/plugins.lock");
    let lock = fs::read_to_string(&lock_path).unwrap();
    fs::write(&lock_path, lock.replace(&tag, "v0.0.1")).unwrap();
    let said = run_line(&ws, "workspace.reload_init", cx);
    assert!(
        said.contains(&format!("use asks for {tag}, but v0.0.1")),
        "{said}"
    );
    let said = run_line(&ws, "plugin.sync", cx);
    assert!(said.starts_with("Synced hello base"), "{said}");
    assert_eq!(lisp("hello/x", cx), "1");
    let lock = fs::read_to_string(&lock_path).unwrap();
    assert!(!lock.contains("v0.0.1"), "{lock}");

    // One file of med's, as it is: no :path.
    let said = cx
        .update(|_, cx| crate::script::eval("(use \"med:hello\" :path \"x\")", cx))
        .unwrap_err()
        .to_string();
    assert!(said.contains("with no :path"), "{said}");

    // From a checkout of med's examples, as they are, with nothing
    // fetched: here one that has no such example.
    let none = project.path("none");
    fs::create_dir_all(&none).unwrap();
    let said = cx.update(|_, cx| {
        let set = format!(
            "(set-option 'med-examples-dir {:?})",
            none.display().to_string()
        );
        crate::script::eval(&set, cx).unwrap();
        crate::script::eval("(use \"med:hello\")", cx).unwrap();
        crate::script::take_message(cx).unwrap_or_default()
    });
    assert!(
        said.contains("med:hello: there is no such example in"),
        "{said}"
    );
    let said = run_line(&ws, "plugin.install", cx);
    assert!(
        said.starts_with("Every plugin from a repository is installed"),
        "{said}"
    );
}

/// `plugin.check` lists, all at once, what startup says only the last
/// of: what was not loaded or not installed, what one plugin did over
/// another, names that are not their module's, and load times.
#[gpui::test]
fn plugin_check_lists_what_is_wrong(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        (
            "config/init.mlisp",
            "(use \"plugins/a\")\n\
             (use \"plugins/b\")\n\
             (use \"plugins/broken\")\n\
             (use \"plugins/off\" :disabled true)\n\
             (use \"gh:someone/med-none\")\n\
             (bind 'normal \"y\" \"a.go\")\n",
        ),
        (
            "config/plugins/a/init.mlisp",
            "(module a)\n\
             (defcommand \"a.go\" \"Go\" (fn () nil))\n\
             (bind 'normal \"y\" \"a.go\")\n\
             (bind 'normal \"x\" \"a.go\")\n\
             (defpanel 'elsewhere :at 'right :width 100 (fn (panel) (text \"a\")))\n",
        ),
        (
            "config/plugins/b/init.mlisp",
            "(module b)\n(bind 'normal \"x\" \"a.go\")\n",
        ),
        (
            "config/plugins/broken/init.mlisp",
            "(module broken)\n(car 5)\n",
        ),
        ("config/plugins/off/init.mlisp", "(module off)\n"),
    ]);
    let (ws, cx) = plugin_window(&project, cx);
    let said = run_line(&ws, "plugin.check", cx);
    let listed = text(&ws, cx);
    assert!(said.ends_with("things to look at: listed"), "{said}");
    assert!(listed.contains("\nNot loaded\n  "), "{listed}");
    assert!(
        listed.contains("broken/init.mlisp:2:1: expected a list"),
        "{listed}"
    );
    assert!(
        listed.contains("\nNot installed\n  gh:someone/med-none: :plugin.install\n"),
        "{listed}"
    );
    // The init file's own binding over a plugin's is not said.
    assert!(
        listed.contains("\nOver another plugin\n  b over a: key x in normal\n"),
        "{listed}"
    );
    assert!(
        listed.contains("\nNot named after their module\n  a: panel elsewhere\n"),
        "{listed}"
    );
    assert!(!listed.contains("a: command a.go"), "{listed}");
    assert!(
        listed.contains("\nTurned off\n  off: in the init file, with :disabled\n"),
        "{listed}"
    );
    // Said once each, though only the last was shown.
    assert!(
        listed.contains("\nSaid when the init file ran\n  ")
            && listed.contains("gh:someone/med-none is not installed"),
        "{listed}"
    );
    assert!(listed.contains(" ms  a\n"), "{listed}");
}

/// Evaluate Lisp from the window, as `:eval` does, and wait for it.
fn eval_from(ws: &Entity<Workspace>, source: &str, cx: &mut VisualTestContext) {
    let source = source.to_string();
    ws.update_in(cx, |_, window, cx| {
        crate::script::eval_from(source, window, cx)
    });
    cx.run_until_parked();
}

/// What programs are told of the plugins: what a module form says, what
/// a module exports, what a plugin did and who did a thing; what changed
/// in each on GitHub, which `plugin.update!` then changes to.
#[gpui::test]
fn programs_are_told_of_the_plugins(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        (
            "config/init.mlisp",
            "(use \"gh:someone/med-zen\")\n\
             (use \"plugins/mine\")\n\
             (use \"plugins/other\")\n\
             (bind 'normal \"<Space>h\" \"other.go\")\n",
        ),
        (
            "config/plugins/mine/init.mlisp",
            "(module mine :description \"Mine\" :med \">=0.1\" :requires (\"plugins/other\")\n\
             \x20 :export (zeta alpha))\n\
             (def zeta 1)\n(def alpha 2)\n(def hidden 3)\n\
             (defcommand \"mine.go\" \"Go\" (fn () nil))\n\
             (bind 'normal \"<Space>m\" \"mine.go\")\n\
             (bind 'normal \"<Space>h\" \"mine.go\")\n",
        ),
        (
            "config/plugins/other/init.mlisp",
            "(module other)\n\
             (defcommand \"other.go\" \"Go\" (fn () nil))\n",
        ),
    ]);
    let zen = project.path("remotes/someone/med-zen.git");
    plugin_repo(
        &zen,
        &[(
            "init.mlisp",
            "(module zen :export (width))\n(def width 80)\n",
        )],
    );
    let (ws, cx) = plugin_window(&project, cx);
    assert_eq!(run_line(&ws, "plugin.install!", cx), "Installed zen");

    let info = |field: &str, cx: &mut VisualTestContext| {
        lisp(&format!("(get (plugin-info \"mine\") {field})"), cx)
    };
    assert_eq!(info(":description", cx), "\"Mine\"");
    assert_eq!(info(":med", cx), "\">=0.1\"");
    assert_eq!(info(":requires", cx), "(\"plugins/other\")");
    assert_eq!(info(":exports", cx), "(alpha zeta)");
    assert_eq!(info(":loaded", cx), "true");
    assert_eq!(
        lisp(
            "(map (fn (did) (list (get did :kind) (or (get did :name) (get did :keys)) \
             (get did :counts))) (get (plugin-info \"mine\") :did))",
            cx
        ),
        "((command \"mine.go\" true) (key \"<Space>h\" false) (key \"<Space>m\" true))"
    );
    assert_eq!(lisp("(plugin-info \"none\")", cx), "nil");
    assert_eq!(lisp("(module-exports 'mine)", cx), "(alpha zeta)");
    assert_eq!(lisp("(module-exports \"none\")", cx), "nil");

    assert_eq!(
        lisp("(get (plugin-owner 'command \"mine.go\") :plugin)", cx),
        "\"mine\""
    );
    // The init file's own: no plugin's.
    assert_eq!(
        lisp("(plugin-owner 'key '(normal \"<Space>h\"))", cx),
        "(:plugin nil :module \"user\" :file \"".to_string()
            + &project.path("config/init.mlisp").display().to_string()
            + "\")"
    );
    assert_eq!(
        lisp(
            "(get (plugin-owner 'key '(normal \"<space>m\")) :plugin)",
            cx
        ),
        "\"mine\""
    );
    assert_eq!(lisp("(plugin-owner 'command \"no.such\")", cx), "nil");

    // What changed in each, asked for from a program.
    let wider = commit_files(
        &zen,
        &[(
            "init.mlisp",
            "(module zen :export (width))\n(def width 100)\n",
        )],
        "make it wider",
    );
    eval_from(
        &ws,
        "(def got nil) (plugin-updates (fn (updates why) (set! got (list updates why))))",
        cx,
    );
    let short = &wider[..7];
    assert_eq!(
        lisp("(map (fn (update) (get update :log)) (first got))", cx),
        format!("((\"{short} make it wider\"))")
    );
    assert_eq!(lisp("(nth 1 got)", cx), "nil");
    assert_eq!(lisp("zen/width", cx), "80");
    // It only tells: `!` changes to what plugin.update listed, with the
    // diff, even when it is asked again since.
    assert_eq!(
        run_line(&ws, "plugin.update", cx),
        "Listed what changed: :plugin.update! to change to it"
    );
    commit_files(
        &zen,
        &[(
            "init.mlisp",
            "(module zen :export (width))\n(def width 120)\n",
        )],
        "wider still",
    );
    eval_from(
        &ws,
        "(plugin-updates (fn (updates why) (set! got (list updates why))))",
        cx,
    );
    assert_eq!(
        lisp(
            "(map (fn (update) (length (get update :log))) (first got))",
            cx
        ),
        "(2)"
    );
    assert_eq!(run_line(&ws, "plugin.update!", cx), "Updated zen");
    assert_eq!(lisp("zen/width", cx), "100");
}

/// A plugin put off until it is needed is loaded then: on its command,
/// which runs once it is; on its keys, which are typed again; on a file
/// of its language, which it is told of; on an import of its module.
/// Until then, what stands in for it is its own.
#[gpui::test]
fn plugins_put_off_are_loaded_when_needed(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        ("b.zig", "const b = 1;\n"),
        (
            "config/init.mlisp",
            "(def configured nil)\n\
             (use \"plugins/rss\" :on-command \"rss.open\")\n\
             (use \"plugins/rss\" :on-command \"rss.other\"\n\
             \x20 :config (fn () (set! configured 'second)))\n\
             (use \"plugins/later\" :on-command \"later.go\")\n\
             (use \"plugins/big\" :on-key '(normal \"Q\"))\n\
             (use \"plugins/zig\" :on-language \"zig\")\n\
             (use \"plugins/lib\" :on-command \"lib.never\")\n\
             (use \"plugins/app\")\n\
             (use \"plugins/bad\" :on-key '(nowhere \"Z\"))\n\
             (use \"plugins/worse\" :on-command \"write\")\n\
             (defn run (line) 'mine)\n",
        ),
        ("config/plugins/bad/init.mlisp", "(module bad)\n"),
        ("config/plugins/later/init.mlisp", "(module later)\n"),
        ("config/plugins/zag/init.mlisp", "(module zag)\n"),
        ("config/plugins/worse/init.mlisp", "(module worse)\n"),
        (
            "config/plugins/rss/init.mlisp",
            "(module rss :export (opened))\n\
             (def opened nil)\n\
             (defcommand \"rss.open\" \"Open\" (fn () (set! opened command-arg)))\n",
        ),
        (
            "config/plugins/big/init.mlisp",
            "(module big :export (pressed))\n\
             (def pressed 0)\n\
             (defcommand \"big.go\" \"Go\"\n\
             \x20 (fn () (set! pressed (+ pressed (if command-count command-count 1)))))\n\
             (bind 'normal \"Q\" \"big.go\")\n",
        ),
        (
            "config/plugins/zig/init.mlisp",
            "(module zig :export (entered))\n\
             (def entered nil)\n\
             (add-hook 'buffer-entered (fn (path) (set! entered path)))\n",
        ),
        (
            "config/plugins/lib/init.mlisp",
            "(module lib :export (v))\n(def v 7)\n",
        ),
        (
            "config/plugins/app/init.mlisp",
            "(module app :export (got))\n(import lib :only (v))\n(def got v)\n",
        ),
    ]);
    let (ws, cx) = plugin_window(&project, cx);
    let state = |name: &str, cx: &mut VisualTestContext| {
        lisp(
            &format!(
                "(list (get (plugin-info \"{name}\") :loaded) (get (plugin-info \"{name}\") :put-off))"
            ),
            cx,
        )
    };
    assert_eq!(state("rss", cx), "(false true)");
    assert_eq!(state("big", cx), "(false true)");
    assert_eq!(state("zig", cx), "(false true)");
    // Imported by another as the init file ran.
    assert_eq!(state("lib", cx), "(true false)");
    assert_eq!(lisp("app/got", cx), "7");
    // What stands in for it is its own.
    assert_eq!(
        lisp("(get (plugin-owner 'command \"rss.open\") :plugin)", cx),
        "\"rss\""
    );
    assert_eq!(
        lisp("(get (plugin-owner 'key '(normal \"Q\")) :plugin)", cx),
        "\"big\""
    );
    // Keys put in a table there is not: said, and the init file goes on.
    assert_eq!(state("bad", cx), "(false false)");
    assert!(
        lisp("(get (plugin-info \"bad\") :error)", cx).contains("nowhere"),
        "{}",
        lisp("(get (plugin-info \"bad\") :error)", cx)
    );
    // A command the editor has: said too.
    assert_eq!(state("worse", cx), "(false false)");
    assert_eq!(lisp("(run \"x\")", cx), "mine");
    let said = run_line(&ws, "plugin.check", cx);
    assert!(said.contains('2'), "{said}");
    let listed = text(&ws, cx);
    assert!(
        listed.contains("\nPut off until they are needed\n  rss: until :rss.open, :rss.other\n"),
        "{listed}"
    );
    assert!(listed.contains("  big: until Q in normal\n"), "{listed}");
    assert!(listed.contains("  zig: until a zig file\n"), "{listed}");
    ws.update_in(cx, |ws, window, cx| {
        ws.run_command(
            "workspace.close_tab",
            &crate::commands::Args::default(),
            window,
            cx,
        )
    });
    cx.run_until_parked();

    // Its command, run once it is loaded.
    run_line(&ws, "rss.open feeds", cx);
    assert_eq!(state("rss", cx), "(true false)");
    assert_eq!(lisp("rss/opened", cx), "\"feeds\"");
    run_line(&ws, "rss.open again", cx);
    assert_eq!(lisp("rss/opened", cx), "\"again\"");
    // The second use's :config, once it is loaded.
    assert_eq!(lisp("configured", cx), "second");

    // Its keys, typed again, with the count typed before them; what
    // stood in for them is then taken away.
    cx.simulate_keystrokes("2 shift-q");
    cx.run_until_parked();
    assert_eq!(state("big", cx), "(true false)");
    assert_eq!(lisp("big/pressed", cx), "2");
    cx.simulate_keystrokes("shift-q");
    cx.run_until_parked();
    assert_eq!(lisp("big/pressed", cx), "3");
    assert_eq!(lisp("(plugin-owner 'command \"big.load\")", cx), "nil");

    // A file of its language, which it is told of.
    let zig = project.path("b.zig");
    eval_from(&ws, &format!("(open-file \"{}\")", zig.display()), cx);
    assert_eq!(state("zig", cx), "(true false)");
    assert_eq!(lisp("zig/entered", cx), format!("\"{}\"", zig.display()));

    // Used with a file of its language up: loaded at once.
    let zag = project.path("config/plugins/zag");
    eval_from(
        &ws,
        &format!("(use \"{}\" :on-language \"zig\")", zag.display()),
        cx,
    );
    assert_eq!(state("zag", cx), "(true false)");

    // Run again, the init file loads at once what was loaded, and puts
    // off again what was not needed.
    run_line(&ws, "plugin.reload", cx);
    assert_eq!(state("rss", cx), "(true false)");
    assert_eq!(state("big", cx), "(true false)");
    assert_eq!(state("later", cx), "(false true)");
}

/// What GitHub found, kept in state.json a few minutes, answers a search
/// with no network; only the last search asked for is answered.
#[gpui::test]
fn a_search_is_answered_from_what_was_kept(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n"), ("config/init.mlisp", "")]);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let found = |repo: &str, stars: u32| {
        format!(
            "{{\"repo\": \"{repo}\", \"description\": \"About {repo}\", \"stars\": {stars}, \
             \"updated\": \"2026-11-30T10:00:00Z\", \"url\": \"https://github.com/{repo}\"}}"
        )
    };
    fs::create_dir_all(project.path("state/plugins")).unwrap();
    fs::write(
        project.path("state/plugins/state.json"),
        format!(
            "{{\"searches\": {{\
             \"harpoon marks\": {{\"at\": {now}, \"found\": [{}, {}]}},\
             \"zig\": {{\"at\": {now}, \"found\": [{}]}}}}}}",
            found("ada/med-harpoon", 42),
            found("bo/harpoon2", 3),
            found("cy/med-zig", 7),
        ),
    )
    .unwrap();
    let (ws, cx) = plugin_window(&project, cx);
    eval_from(
        &ws,
        "(def answers nil)\
         (plugin-search \"zig\" (fn (found why) (set! answers (cons 'zig answers))))\
         (plugin-search \"  harpoon   marks \" \
           (fn (found why) (set! answers (cons (list found why) answers))))",
        cx,
    );
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    assert_eq!(lisp("(length answers)", cx), "1");
    assert_eq!(
        lisp(
            "(map (fn (found) (list (get found :repo) (get found :stars))) \
             (first (first answers)))",
            cx
        ),
        "((\"ada/med-harpoon\" 42) (\"bo/harpoon2\" 3))"
    );
    assert_eq!(lisp("(nth 1 (first answers))", cx), "nil");
}

/// med:plugins: the plugins listed, turned off from there; one found on
/// GitHub put in the init file, not saved.
#[gpui::test]
fn the_plugins_screen(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        (
            "config/init.mlisp",
            "(use \"med:plugins\")\n(use \"plugins/mine\")\n",
        ),
        ("config/plugins/mine/init.mlisp", "(module mine)\n"),
    ]);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    fs::create_dir_all(project.path("state/plugins")).unwrap();
    fs::write(
        project.path("state/plugins/state.json"),
        format!(
            "{{\"searches\": {{\"harpoon\": {{\"at\": {now}, \"found\": [\
             {{\"repo\": \"ada/med-harpoon\", \"description\": null, \"stars\": 42, \
             \"updated\": \"2026-11-30T10:00:00Z\", \
             \"url\": \"https://github.com/ada/med-harpoon\"}}]}}}}}}"
        ),
    )
    .unwrap();
    let (ws, cx) = plugin_window(&project, cx);
    let init = project.path("config/init.mlisp");
    cx.update(|_, cx| {
        cx.global_mut::<crate::Settings>().examples_dir = Some(examples_dir());
        assert!(crate::script::run_init(&init, cx));
    });
    assert_eq!(lisp("(length (plugins))", cx), "2");

    eval_from(&ws, "(run \"plugins.open\")", cx);
    assert!(shown("plugins", cx));
    // What it draws, as it is drawn: a layout may only describe.
    let draws = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let vars = crate::panel::Vars::default().set("focused", true);
            crate::panel::layout("plugins", vars, cx).map(|_| ())
        })
    };
    assert_eq!(lisp("(in-module plugins) (length (plugins-rows))", cx), "2");
    cx.simulate_keystrokes("j enter");
    cx.run_until_parked();
    assert_eq!(lisp("(in-module plugins) plugins-selected", cx), "1");
    assert_eq!(lisp("(in-module plugins) plugins-detail", cx), "true");
    assert_eq!(
        lisp("(in-module plugins) (first plugins-lines)", cx),
        "\"plugins/mine\""
    );
    if let Err(error) = draws(cx) {
        panic!("{error}");
    }
    // Turned off on this computer: the init file runs again without it,
    // and the screen, still up, shows that.
    cx.simulate_keystrokes("d");
    cx.run_until_parked();
    assert_eq!(lisp("(get (plugin-info \"mine\") :enabled)", cx), "false");
    assert!(shown("plugins", cx));
    assert_eq!(
        lisp(
            "(in-module plugins) (map (fn (row) (get row :enabled)) (plugins-rows))",
            cx
        ),
        "(true false)"
    );
    if let Err(error) = draws(cx) {
        panic!("{error}");
    }

    // Found on GitHub, and put at the end of the init file, unsaved.
    eval_from(&ws, "(run \"plugins.open\")", cx);
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    assert_eq!(lisp("(in-module plugins) plugins-tab", cx), "search");
    cx.simulate_input("harpoon");
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    assert_eq!(
        lisp(
            "(in-module plugins) (map (fn (found) (get found :repo)) plugins-found)",
            cx
        ),
        "(\"ada/med-harpoon\")"
    );
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(!shown("plugins", cx));
    assert_eq!(active_file(&ws, cx), Some(init.clone()));
    assert_eq!(
        text(&ws, cx),
        "(use \"med:plugins\")\n(use \"plugins/mine\")\n(use \"gh:ada/med-harpoon\")\n"
    );
    assert_eq!(
        fs::read_to_string(&init).unwrap(),
        "(use \"med:plugins\")\n(use \"plugins/mine\")\n"
    );
    // On the line put there, to read it before it is written.
    assert_eq!(cursor(&ws, cx).0, 3);
    // Not twice.
    eval_from(&ws, "(plugin-add \"gh:ada/med-harpoon\")", cx);
    assert_eq!(
        message(&ws, cx),
        "The init file uses gh:ada/med-harpoon already"
    );
}

/// What a plugin needs stays as it was installed: at the ref the init
/// file gives it, and only as it was listed; on a computer that has none
/// of them, `plugin.sync` brings back all from the lockfile at once.
#[gpui::test]
fn plugin_requirements_stay_as_installed(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        (
            "config/init.mlisp",
            "(use \"gh:someone/med-app\" :ref \"v1\")\n\
             (use \"gh:someone/med-lib\" :ref \"v1\")\n",
        ),
    ]);
    let remote = |name: &str| project.path(&format!("remotes/someone/med-{name}.git"));
    plugin_repo(
        &remote("app"),
        &[(
            "init.mlisp",
            "(module app :requires (\"gh:someone/med-lib\") :export (x))\n\
             (def x (lib/y))\n",
        )],
    );
    git_in(&remote("app"), &["tag", "v1"]);
    commit_files(
        &remote("app"),
        &[(
            "init.mlisp",
            "(module app :requires (\"gh:someone/med-lib\" \"gh:someone/med-extra\") \
             :export (x))\n(def x (+ (lib/y) (extra/z)))\n",
        )],
        "needs extra",
    );
    git_in(&remote("app"), &["tag", "v2"]);
    plugin_repo(
        &remote("lib"),
        &[("init.mlisp", "(module lib :export (y))\n(defn y () 1)\n")],
    );
    git_in(&remote("lib"), &["tag", "v1"]);
    commit_files(
        &remote("lib"),
        &[("init.mlisp", "(module lib :export (y))\n(defn y () 2)\n")],
        "two",
    );
    plugin_repo(
        &remote("extra"),
        &[("init.mlisp", "(module extra :export (z))\n(defn z () 40)\n")],
    );
    let (ws, cx) = plugin_window(&project, cx);
    let said = run_line(&ws, "plugin.install!", cx);
    assert!(said.starts_with("Installed app lib"), "{said}");
    assert_eq!(lisp("app/x", cx), "1");

    // Needed first, then named with a ref: the ref the init file gives.
    let said = run_line(&ws, "workspace.reload_init", cx);
    assert!(!said.contains("use asks for"), "{said}");
    let said = run_line(&ws, "plugin.sync", cx);
    assert!(said.starts_with("Every plugin is as"), "{said}");
    let said = run_line(&ws, "plugin.update", cx);
    assert!(!said.contains("med-lib"), "{said}");

    // A new requirement is not installed unseen.
    let init = project.path("config/init.mlisp");
    let text = fs::read_to_string(&init)
        .unwrap()
        .replace("med-app\" :ref \"v1\"", "med-app\" :ref \"v2\"");
    fs::write(&init, text).unwrap();
    run_line(&ws, "workspace.reload_init", cx);
    let said = run_line(&ws, "plugin.sync", cx);
    assert!(said.starts_with("Synced app"), "{said}");
    assert!(
        said.contains("gh:someone/med-app needs gh:someone/med-extra, which is not installed"),
        "{said}"
    );
    let lock = project.path("config/plugins.lock");
    assert!(!fs::read_to_string(&lock).unwrap().contains("med-extra"));
    run_line(&ws, "plugin.install", cx);
    let said = run_line(&ws, "plugin.install!", cx);
    assert!(said.starts_with("Installed extra"), "{said}");
    assert_eq!(lisp("app/x", cx), "41");

    // Another computer: nothing checked out, the lockfile as it is.
    fs::remove_dir_all(project.path("state/plugins")).unwrap();
    run_line(&ws, "workspace.reload_init", cx);
    let said = run_line(&ws, "plugin.sync", cx);
    assert!(said.starts_with("Synced app lib extra"), "{said}");
    assert!(!said.contains("not installed"), "{said}");
    assert_eq!(lisp("app/x", cx), "41");
}

#[gpui::test]
fn programs_load_files_and_hear_of_changes(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        (
            "config/init.mlisp",
            "(def seen nil)\n\
             (load \"lib/hooks.mlisp\")\n\
             (load \"lib/broken.mlisp\")\n\
             (def after 'ran)\n",
        ),
        (
            "config/lib/hooks.mlisp",
            "(add-hook 'opened (fn () (set! seen (cons 'opened seen))))\n\
             (add-hook 'files-changed (fn () (set! seen (cons 'changed seen))))\n\
             (load \"more.mlisp\")\n",
        ),
        ("config/lib/more.mlisp", "(def more 'loaded)\n"),
        ("config/lib/broken.mlisp", "\n(car 5)\n"),
    ]);
    let init = project.path("config/init.mlisp");
    let said = cx.update(|cx| {
        crate::init(cx);
        cx.global_mut::<crate::Settings>().lsp = false;
        assert!(crate::script::run_init(&init, cx));
        bind_example_keys(cx);
        crate::script::take_message(cx)
    });
    // A file is looked for beside the one that loads it, and what goes
    // wrong in it is said with its own name and line, and stays there:
    // the file that loads it goes on.
    assert_eq!(
        said,
        Some(format!(
            "{}:2:1: expected a list, got 5",
            project.path("config/lib/broken.mlisp").display()
        ))
    );
    let after = cx.update(|cx| crate::script::eval("after", cx).unwrap().to_string());
    assert_eq!(after, "ran");
    let root = project.0.clone();
    let files = vec![project.path("a.txt")];
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new(root, files, window, cx));
    cx.run_until_parked();
    assert_eq!(lisp("more", cx), "loaded");

    // The window coming up is heard of, and so is a file being written.
    assert_eq!(lisp("seen", cx), "(opened)");
    cx.simulate_keystrokes("x : w enter");
    cx.run_until_parked();
    assert_eq!(lisp("seen", cx), "(changed opened)");
    assert_eq!(text(&ws, cx), "\n");

    // What is not a hook, or not a file, is said to be so.
    let error = |source: &str, cx: &mut VisualTestContext| {
        cx.update(|_, cx| crate::script::eval(source, cx).unwrap_err().to_string())
    };
    assert_eq!(
        error("(add-hook 'closed (fn () 1))", cx),
        "1:1: closed is not a hook (opened files-changed locations locations-changed keys-pending \
         buffer-entered buffer-changed buffer-written cursor-moved mode-changed diagnostics-changed \
         terminal-exited theme-changed panel-tab-closed window-blurred window-focused \
         git-mark-clicked)"
    );
    assert!(
        error("(load \"/nowhere/at/all.mlisp\")", cx).starts_with("1:1: /nowhere/at/all.mlisp: ")
    );

    // Running the init file again forgets the hooks it set before, and
    // the names: had a hook been kept, it would find `seen` defined anew.
    cx.update(|_, cx| {
        crate::script::run_init(&project.path("config/nope.mlisp"), cx);
        bind_example_keys(cx);
    });
    assert!(cx.update(|_, cx| crate::script::eval("seen", cx)).is_err());
    lisp("(def seen 'forgotten)", cx);
    cx.simulate_keystrokes("i z escape : w enter");
    cx.run_until_parked();
    assert_eq!(lisp("seen", cx), "forgotten");
}

/// A file that declares a module keeps its names to itself: its hooks and
/// commands find them, the init file reaches what it exports, and what is
/// typed afterwards is the user's again.
#[gpui::test]
fn a_program_in_a_module_keeps_its_names_to_itself(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        (
            "config/init.mlisp",
            "(load \"lib/notes.mlisp\")\n(set! notes/prefix \"seen: \")\n",
        ),
        (
            "config/lib/notes.mlisp",
            "(module notes :export (prefix heard))\n\
             (def prefix \"\")\n\
             (def heard nil)\n\
             (defn note (what) (str prefix what))\n\
             (add-hook 'files-changed (fn () (set! heard (note \"saved\"))))\n\
             (defcommand \"notes.say\" \"Say what was heard\" (fn () (message (note heard))))\n",
        ),
    ]);
    let init = project.path("config/init.mlisp");
    cx.update(|cx| {
        crate::init(cx);
        cx.global_mut::<crate::Settings>().lsp = false;
        assert!(crate::script::run_init(&init, cx));
        bind_example_keys(cx);
        assert_eq!(crate::script::take_message(cx), None);
    });
    let root = project.0.clone();
    let files = vec![project.path("a.txt")];
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new(root, files, window, cx));
    cx.run_until_parked();

    cx.simulate_keystrokes(": w enter");
    cx.run_until_parked();
    assert_eq!(lisp("notes/heard", cx), r#""seen: saved""#);
    cx.simulate_keystrokes(":");
    cx.simulate_input("notes.say");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(message(&ws, cx), "seen: seen: saved");

    // What it does not export is its own, and :eval is the user's.
    assert_eq!(eval_in(&ws, "(note 1)", cx), "1:1: note is not defined");
    assert_eq!(eval_in(&ws, "(def heard 'mine)", cx), "heard");
    assert_eq!(
        lisp("(list heard notes/heard)", cx),
        r#"(mine "seen: saved")"#
    );

    // Run again, the file declares its module again.
    cx.update(|_, cx| {
        assert!(crate::script::run_init(&init, cx));
        assert_eq!(crate::script::take_message(cx), None);
    });
    assert_eq!(lisp("notes/prefix", cx), r#""seen: ""#);
}

/// A tab a module's program made, with the module no longer loaded once
/// the init file has run again: writing it says so, and nothing worse.
#[gpui::test]
fn a_tab_of_a_module_no_longer_loaded_says_so(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        ("config/init.mlisp", "(load \"lib/pad.mlisp\")\n"),
        ("config/plain.mlisp", "(def plain true)\n"),
        (
            "config/lib/pad.mlisp",
            "(module pad)\n\
             (def kept nil)\n\
             (defcommand \"pad.open\" \"Open the pad\"\n\
               (fn () (open-scratch \"pad\" \"one\" (fn (text) (set! kept text)))))\n",
        ),
    ]);
    let (ws, cx) = open_with(&[], &project, &["a.txt"], cx);
    cx.update(|_, cx| {
        assert!(crate::script::run_init(
            &project.path("config/init.mlisp"),
            cx
        ));
        bind_example_keys(cx);
    });
    cx.simulate_keystrokes(":");
    cx.simulate_input("pad.open");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "one\n");

    cx.update(|_, cx| {
        assert!(crate::script::run_init(
            &project.path("config/plain.mlisp"),
            cx
        ));
        bind_example_keys(cx);
    });
    cx.simulate_keystrokes("i x escape : w enter");
    cx.run_until_parked();
    assert!(
        message(&ws, cx).contains("module pad is not loaded any more"),
        "{}",
        message(&ws, cx)
    );
    assert_eq!(lisp("plain", cx), "true");
}

/// Running the init file again forgets everything programs did, and puts
/// back what they changed, so that the editor is as the file makes it.
#[gpui::test]
fn running_the_init_file_again_forgets_what_programs_did(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n")]);
    let (_ws, cx) = open_with(&[], &project, &["a.txt"], cx);
    let shortcuts =
        |cx: &mut VisualTestContext| cx.update(|_, cx| cx.key_bindings().borrow().bindings().len());
    cx.update(|_, cx| crate::script::run_init(&project.path("nope.mlisp"), cx));
    let before = shortcuts(cx);
    lisp(
        r#"(do
             (def mine 1)
             (defcommand "user.mine" "Mine" (fn () nil))
             (bind 'normal "Q" "user.mine")
             (defkeys 'listing)
             (bind 'listing "q" "user.mine")
             (defpanel 'notes (fn (panel) (col)))
             (bind 'notes "q" "user.mine")
             (bind 'app "cmd-k" "user.mine")
             (bind 'app "cmd-j" "user.mine")
             (unbind 'app "cmd-j")
             (set-option 'wrap true)
             (set-option 'auto-pairs false))"#,
        cx,
    );
    assert_eq!(shortcuts(cx), before + 3);

    cx.update(|_, cx| crate::script::run_init(&project.path("nope.mlisp"), cx));
    assert!(cx.update(|_, cx| crate::script::eval("mine", cx)).is_err());
    cx.update(|_, cx| {
        assert!(
            cx.global::<crate::commands::Commands>()
                .get("user.mine")
                .is_none()
        );
        // Every key, the example keys too: they came from programs.
        let keymap = &cx.global::<crate::VimGlobal>().0.keymap;
        assert!(keymap.is_empty(MapMode::Normal));
        assert!(!keymap.has_table("listing"));
        assert_eq!(cx.global::<PanelKeymaps>().command("notes", "q"), None);
        assert!(!cx.global::<UserPanels>().has_context("notes"));
        let keymap = cx.key_bindings();
        let commands = keymap
            .borrow()
            .bindings()
            .filter(|binding| {
                let action = binding.action().as_any();
                action
                    .downcast_ref::<crate::commands::RunCommand>()
                    .is_some()
            })
            .count();
        assert_eq!(commands, 0);
        assert!(!cx.global::<crate::Settings>().wrap);
        assert!(cx.global::<crate::VimGlobal>().0.auto_pairs);
    });
    assert_eq!(shortcuts(cx), before);

    // What is put back is what there was before a program changed it
    // this time round.
    lisp("(set-option 'wrap true)", cx);
    cx.update(|_, cx| crate::script::run_init(&project.path("nope.mlisp"), cx));
    assert!(!cx.update(|_, cx| cx.global::<crate::Settings>().wrap));
}

/// A program can have the init file run again: once it is done, as it
/// has the interpreter until then.
#[gpui::test]
fn a_program_runs_the_init_file_again(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        (
            "config/init.mlisp",
            "(def runs 'again)\n(bind 'normal \"Q\" \"workspace.next_tab\")\n",
        ),
    ]);
    let (ws, cx) = open_with(&[], &project, &["a.txt"], cx);
    let init = project.path("config/init.mlisp");
    cx.update(|_, cx| {
        assert!(crate::script::run_init(&init, cx));
        bind_example_keys(cx);
    });
    lisp("(def mine 1)", cx);
    let said = eval_in(&ws, r#"(run "workspace.reload_init")"#, cx);
    assert_eq!(said, format!("Ran {}", init.display()));
    assert_eq!(lisp("runs", cx), "again");
    assert!(cx.update(|_, cx| crate::script::eval("mine", cx)).is_err());
}

/// What a program asked to be called with once it is done is not called
/// once the init file has been run again: the program is forgotten.
#[gpui::test]
fn what_a_forgotten_program_waits_for_is_not_called(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n")]);
    let (_ws, cx) = open_with(&[], &project, &["a.txt"], cx);
    let wait_for_it = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let callback = crate::script::eval("(fn (x) (set! heard 'called))", cx).unwrap();
            crate::script::in_background(cx, callback, || (), |()| vec![med_lisp::Value::Nil]);
        })
    };
    lisp("(def heard 'nothing)", cx);
    wait_for_it(cx);
    cx.run_until_parked();
    assert_eq!(lisp("heard", cx), "called");

    wait_for_it(cx);
    cx.update(|_, cx| crate::script::run_init(&project.path("nope.mlisp"), cx));
    lisp("(def heard 'nothing)", cx);
    cx.run_until_parked();
    assert_eq!(lisp("heard", cx), "nothing");
}

/// A tab a program made keeps its keys and what `:w` does there when the
/// init file runs again: they find the program as it is defined anew.
#[gpui::test]
fn a_program_tab_goes_on_working_when_the_init_file_runs_again(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        (
            "config/init.mlisp",
            "(def saved nil)\n\
             (defkeys 'mine)\n\
             (defcommand \"user.mark\" \"Mark\" (fn () (set! saved 'marked)))\n\
             (bind 'mine \"M\" \"user.mark\")\n",
        ),
    ]);
    let (ws, cx) = open_with(&[], &project, &["a.txt"], cx);
    let init = project.path("config/init.mlisp");
    let reload = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            assert!(crate::script::run_init(&init, cx));
            bind_example_keys(cx);
        })
    };
    reload(cx);
    // On one line: the command line takes a line break for enter.
    eval_in(
        &ws,
        r#"(do (open-scratch "notes" "one" (fn (text) (set! saved text))) (set-buffer-keys '(mine)))"#,
        cx,
    );
    assert_eq!(eval_in(&ws, "(buffer-keys)", cx), r#"("mine")"#);

    reload(cx);
    assert_eq!(
        eval_in(&ws, "(list (scratch-name) (buffer-keys))", cx),
        r#"("notes" ("mine"))"#
    );
    cx.simulate_keystrokes("M");
    cx.run_until_parked();
    assert_eq!(lisp("saved", cx), "marked");
    cx.simulate_keystrokes("i x escape : w enter");
    cx.run_until_parked();
    assert_eq!(lisp("saved", cx), r#""xone\n""#);
}

#[gpui::test]
fn programs_load_files_kept_from_github(cx: &mut TestAppContext) {
    // Files downloaded before: loading them again needs no network.
    let project = Project::new(&[
        (
            "github/me/conf/v1/lib/tree.mlisp",
            "(def tree 'kept)\n(load \"../more.mlisp\")\n",
        ),
        ("github/me/conf/v1/more.mlisp", "(def more tree)\n"),
        ("github/me/conf/HEAD/broken.mlisp", "\n(car 5)\n"),
        (
            "config/init.mlisp",
            "(load \"gh:me/conf/lib/tree.mlisp@v1\")\n",
        ),
    ]);
    let init = project.path("config/init.mlisp");
    let eval = |source: &str, cx: &mut TestAppContext| {
        cx.update(|cx| crate::script::eval(source, cx).map(|value| value.to_string()))
            .map_err(|error| error.to_string())
    };
    cx.update(|cx| {
        crate::init(cx);
        cx.global_mut::<crate::Settings>().lsp = false;
        cx.global_mut::<crate::Settings>().github_dir = Some(project.path("github"));
        assert!(crate::script::run_init(&init, cx));
        assert_eq!(crate::script::take_message(cx), None);
    });
    // A file beside one from GitHub is from the same repository and ref.
    assert_eq!(eval("more", cx).unwrap(), "kept");

    // What goes wrong is said with the file's GitHub name.
    assert_eq!(
        eval("(load \"gh:me/conf/broken.mlisp\")", cx).unwrap(),
        "nil"
    );
    assert_eq!(
        cx.update(crate::script::take_message).as_deref(),
        Some("gh:me/conf/broken.mlisp:2:1: expected a list, got 5")
    );
    assert!(
        eval("(load \"gh:me/conf/../x.mlisp\")", cx)
            .unwrap_err()
            .contains("outside the repository")
    );
    assert!(
        eval("(load \"gh:me/conf/x.mlisp\" :now)", cx)
            .unwrap_err()
            .contains("is not :fetch")
    );

    // With nowhere to keep them, files are not taken from GitHub.
    cx.update(|cx| cx.global_mut::<crate::Settings>().github_dir = None);
    assert_eq!(
        eval("(load \"gh:me/conf/lib/tree.mlisp@v1\")", cx).unwrap_err(),
        "1:1: gh:me/conf/lib/tree.mlisp@v1: there is nowhere to keep it"
    );
}

#[gpui::test]
fn a_popup_says_how_to_get_keys(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n")]);
    let (ws, cx) = open_window(false, &[], &project, &["a.txt"], cx);
    let shown = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| ws.welcome_shown(cx))
    };
    let reason = cx
        .update(|_, cx| crate::defaults::no_keys_reason(cx))
        .unwrap();
    assert!(reason.contains("init.mlisp"), "{reason}");
    assert!(shown(&ws, cx));

    // Out of the way while `:` is typed, back after.
    cx.simulate_keystrokes(":");
    assert!(!shown(&ws, cx));
    cx.simulate_keystrokes("escape");
    assert_eq!(mode(&ws, cx), Mode::Normal);
    assert!(shown(&ws, cx));
    // Escape puts it away.
    cx.simulate_keystrokes("escape");
    assert!(!shown(&ws, cx));
}

#[gpui::test]
fn the_popup_goes_once_keys_are_bound(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n")]);
    let (ws, cx) = open_window(false, &[], &project, &["a.txt"], cx);
    let shown = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| ws.welcome_shown(cx))
    };
    assert!(shown(&ws, cx));
    let config = project.path("config");
    cx.update(|_, cx| cx.global_mut::<crate::Settings>().examples_dir = Some(examples_dir()));
    ws.update_in(cx, |ws, window, cx| {
        ws.install_default_config(&config, examples(), false, window, cx)
    });
    cx.run_until_parked();
    assert!(!shown(&ws, cx));
    assert_eq!(cx.update(|_, cx| crate::defaults::no_keys_reason(cx)), None);
}

#[gpui::test]
fn installs_keys_into_an_editor_that_has_none(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\ntwo\n")]);
    let (ws, cx) = open_window(false, &[], &project, &["a.txt"], cx);
    let said = ws.read_with(cx, |ws, _| ws.message.clone()).unwrap();
    assert!(said.contains(":install_default_config"), "{said}");

    // No key does anything but `:`.
    cx.simulate_keystrokes("j d d");
    assert_eq!(text(&ws, cx), "one\ntwo\n");
    assert_eq!(cursor(&ws, cx), (1, 1));
    cx.simulate_keystrokes(":");
    assert_eq!(mode(&ws, cx), Mode::Command);
    cx.simulate_keystrokes("escape");
    assert_eq!(mode(&ws, cx), Mode::Normal);
    // And what is typed after it runs.
    cx.simulate_keystrokes(": w enter");
    cx.run_until_parked();
    let said = ws.read_with(cx, |ws, _| ws.message.clone()).unwrap();
    assert!(said.contains("written"), "{said}");

    // med's examples as they are here, not installed.
    let config = project.path("config");
    cx.update(|_, cx| cx.global_mut::<crate::Settings>().examples_dir = Some(examples_dir()));
    ws.update_in(cx, |ws, window, cx| {
        ws.install_default_config(&config, examples(), false, window, cx)
    });
    cx.run_until_parked();
    assert_eq!(
        ws.read_with(cx, |ws, _| ws.message.clone()).as_deref(),
        Some(format!("Wrote the example configuration to {}", config.display()).as_str())
    );
    assert!(config.join("init.mlisp").is_file());
    cx.simulate_keystrokes("j d d");
    assert_eq!(text(&ws, cx), "one\n");

    // A second time, nothing is overwritten unless asked.
    fs::write(config.join("init.mlisp"), "; mine\n").unwrap();
    ws.update_in(cx, |ws, window, cx| {
        ws.install_default_config(&config, examples(), false, window, cx)
    });
    let said = ws.read_with(cx, |ws, _| ws.message.clone()).unwrap();
    assert!(said.contains(":install_default_config!"), "{said}");
    assert_eq!(
        fs::read_to_string(config.join("init.mlisp")).unwrap(),
        "; mine\n"
    );
}

#[gpui::test]
fn the_examples_load_together(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n"), ("b.txt", "b\n")]);
    let config = Project::new(&[(
        "init.mlisp",
        "(use \"med:tree\")\n(use \"med:dired\")\n(use \"med:rss\")\n(use \"med:images\")\n\
         (use \"med:auto-save\")\n(use \"med:make\")\n(use \"med:init\")\n",
    )]);
    // Each a plugin in its own module, as it is installed; the ones
    // med:init leaves out first, for its space e to be oil's.
    let init = config.path("init.mlisp");
    let said = cx.update(|cx| {
        crate::init(cx);
        cx.global_mut::<crate::Settings>().lsp = false;
        cx.global_mut::<crate::Settings>().examples_dir = Some(examples_dir());
        assert!(crate::script::run_init(&init, cx));
        crate::script::take_message(cx)
    });
    assert_eq!(said, None);
    let root = project.0.clone();
    let files = vec![project.path("a.txt")];
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new(root, files, window, cx));
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| ws.message.clone()), None);
    let panels = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let panels = cx.global::<UserPanels>();
            panels.names().map(String::from).collect::<Vec<_>>()
        })
    };
    assert_eq!(
        panels(cx),
        [
            "tree",
            "dired-prompt",
            "newsticker",
            "images",
            "image",
            // What med:init `:requires`, in that order.
            "oil-confirm",
            "picker",
            "structural",
            "git-confirm",
            "git-prompt",
            "git-hunk",
            "statusline",
            "titlebar",
            "titlebar-branches",
            "plugins",
            "which-key"
        ]
    );

    // `:help` shows what every command says of itself: the editor's own
    // and the examples' all say something.
    let silent: Vec<String> = cx.update(|_, cx| {
        let commands = cx.global::<crate::commands::Commands>().all();
        commands
            .iter()
            .filter(|command| command.description.trim().is_empty())
            .map(|command| command.name.to_string())
            .collect()
    });
    assert_eq!(silent, Vec::<String>::new(), "commands with no description");
    // The title bar found the picker loaded, and gave it the branches.
    assert!(cx.update(|_, cx| {
        let commands = cx.global::<crate::commands::Commands>();
        commands.get("picker.branches").is_some()
    }));

    // med's own plugins, together, have nothing wrong with them; what
    // keys binds over vim is only listed.
    ws.update_in(cx, |ws, window, cx| {
        ws.run_command(
            "plugin.check",
            &crate::commands::Args::default(),
            window,
            cx,
        )
    });
    let said = ws.read_with(cx, |ws, _| ws.message.clone().unwrap_or_default());
    assert_eq!(said, "No problem found with the plugins");
    assert!(text(&ws, cx).contains("keys over vim: "));
    ws.update_in(cx, |ws, window, cx| {
        ws.run_command(
            "workspace.close_tab",
            &crate::commands::Args::default(),
            window,
            cx,
        )
    });

    // space e lists the file's directory, as oil.nvim, and the leader
    // keys work from the listing as they do from a file.
    cx.simulate_keystrokes("space e");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "a.txt\nb.txt\n");
    // g ? lists all of the listing's keys.
    cx.simulate_keystrokes("g ?");
    cx.run_until_parked();
    assert!(shown("which-key", cx));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!shown("which-key", cx));
    cx.simulate_keystrokes("space f");
    cx.run_until_parked();
    assert!(shown("picker", cx));
    cx.simulate_input("b.t");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(active_file(&ws, cx), Some(project.path("b.txt")));
    // Put away without choosing, the picker leaves the keyboard in the
    // listing it was called from, and a file opened from there takes the
    // listing's place.
    cx.simulate_keystrokes("space e");
    cx.run_until_parked();
    assert_eq!(cursor(&ws, cx), (2, 1));
    cx.simulate_keystrokes("space f");
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!shown("picker", cx));
    cx.simulate_keystrokes("g g enter");
    cx.run_until_parked();
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));
    let titles = tab_titles(&ws, cx);
    assert!(
        !titles.iter().any(|title| title.starts_with("oil://")),
        "{titles:?}"
    );

    // Run again, the init file leaves one of each panel, and they still
    // have a project to show.
    cx.simulate_keystrokes(":");
    cx.simulate_input("workspace.reload_init");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(
        ws.read_with(cx, |ws, _| ws.message.clone().unwrap_or_default()),
        format!("Ran {}", init.display())
    );
    assert_eq!(
        panels(cx),
        [
            "tree",
            "dired-prompt",
            "newsticker",
            "images",
            "image",
            // What med:init `:requires`, in that order.
            "oil-confirm",
            "picker",
            "structural",
            "git-confirm",
            "git-prompt",
            "git-hunk",
            "statusline",
            "titlebar",
            "titlebar-branches",
            "plugins",
            "which-key"
        ]
    );
    cx.simulate_keystrokes("space e");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "a.txt\nb.txt\n");
    cx.simulate_keystrokes("space e");
    cx.run_until_parked();
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));
    cx.simulate_keystrokes("space g");
    // This is no repository: git says so, and no tab is opened for it.
    assert!(wait_for(cx, |cx| message(&ws, cx).contains("not a git repository")));
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));
    assert_eq!(tab_titles(&ws, cx), ["a.txt", "b.txt"]);
}

#[gpui::test]
fn shows_the_keys_that_can_come_next(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\ntwo\nthree\n"), ("b.txt", "b\n")]);
    let (ws, cx) = open_with(&[TREE, WHICH_KEY], &project, &["a.txt"], cx);
    let wait = |milliseconds: u64, cx: &mut VisualTestContext| {
        cx.executor()
            .advance_clock(Duration::from_millis(milliseconds));
        cx.run_until_parked();
    };
    // What is listed for a key: what it does, and what goes on from it.
    let listed = |key: &str, cx: &mut VisualTestContext| {
        let find = format!(
            r#"(let ((item (car (filter (fn (item) (= (get item :key) "{key}"))
                                        which-key-items))))
                 (list (get item :label) (get item :group)))"#
        );
        lisp(&find, cx)
    };

    // Nothing until the user has hesitated over a half-typed command.
    cx.simulate_keystrokes("j g");
    wait(299, cx);
    assert!(!shown("which-key", cx));
    wait(1, cx);
    assert!(shown("which-key", cx));
    assert_eq!(lisp("which-key-typed", cx), "\"g\"");
    // A command of the editor's says what it does; one of the engine's
    // has its name.
    assert_eq!(
        listed("r", cx),
        r#"("List the references to the symbol under the cursor" nil)"#
    );
    assert_eq!(listed("g", cx), r#"("motion.goto_first_line" nil)"#);
    // The next key is the editor's, and the list goes when it is done.
    cx.simulate_keystrokes("g");
    cx.run_until_parked();
    assert!(!shown("which-key", cx));
    assert_eq!(cursor(&ws, cx), (1, 1));
    // Typed without a pause, nothing is shown at all.
    cx.simulate_keystrokes("j g g");
    wait(1000, cx);
    assert!(!shown("which-key", cx));
    assert_eq!(cursor(&ws, cx), (1, 1));

    // A key that is a command by itself waits for the next one, however
    // long that takes, and escape gives up on it.
    cx.simulate_keystrokes("space");
    wait(60_000, cx);
    assert!(shown("which-key", cx));
    assert_eq!(cursor(&ws, cx), (1, 1));
    assert_eq!(
        listed("w", cx),
        r#"("Write the file; given a name, write it under that name; with ! even if it changed on disk" nil)"#
    );
    assert_eq!(
        listed("e", cx),
        r#"("Go to the file tree, or put it away" nil)"#
    );
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!shown("which-key", cx));
    assert_eq!(cursor(&ws, cx), (1, 1));

    // Keys that only start longer bindings are a group: so many keys, or
    // the name it was given. Keys that stand for keys say which.
    lisp(
        r#"(do (bind 'normal "<Space>gs" "workspace.save")
               (bind 'normal "<Space>gq" "workspace.close_tab")
               (bind 'normal "<Space>t" "workspace.next_tab")
               (bind 'normal "<Space>tt" "workspace.prev_tab")
               (bind-keys 'normal "<Space>y" "y$"))"#,
        cx,
    );
    cx.simulate_keystrokes("space");
    wait(300, cx);
    assert_eq!(listed("g", cx), r#"(nil "+2 keys")"#);
    assert_eq!(listed("t", cx), r#"("Go to the next tab" "+1 keys")"#);
    assert_eq!(listed("y", cx), r#"("→ y$" nil)"#);
    // Once up, the list follows the keys without waiting again.
    cx.simulate_keystrokes("g");
    cx.run_until_parked();
    assert!(shown("which-key", cx));
    assert_eq!(lisp("which-key-typed", cx), "\"<Space>g\"");
    assert_eq!(
        lisp("(map (fn (item) (get item :key)) which-key-items)", cx),
        r#"("q" "s")"#
    );
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    lisp(r#"(which-key-name "<Space>g" "go")"#, cx);
    cx.simulate_keystrokes("space");
    wait(300, cx);
    assert_eq!(listed("g", cx), r#"(nil "+go")"#);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!shown("which-key", cx));

    // How it is laid out: down the columns, then across, and each key
    // drawn without complaint.
    assert_eq!(
        lisp("(which-key-split 4 2 '(1 2 3 4 5))", cx),
        "((1 2) (3 4) (5) nil)"
    );
    lisp("(map which-key-entry which-key-items)", cx);

    // A key that is taken as it is has nothing to list, nor has a count,
    // nor an operator: any motion can follow that.
    for keys in ["f", "\"", "2", "d"] {
        cx.simulate_keystrokes(keys);
        wait(1000, cx);
        assert!(!shown("which-key", cx), "{keys}");
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
    }
    // The start of a motion after an operator has.
    cx.simulate_keystrokes("d g");
    wait(300, cx);
    assert!(shown("which-key", cx));
    assert_eq!(lisp("which-key-typed", cx), "\"dg\"");
    assert_eq!(listed("g", cx), r#"("motion.goto_first_line" nil)"#);
    assert_eq!(listed("r", cx), "(nil nil)");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    // Every motion is listed for an operator if that is wanted.
    lisp("(set! which-key-after-operator true)", cx);
    cx.simulate_keystrokes("d");
    wait(300, cx);
    assert!(shown("which-key", cx));
    assert_eq!(listed("w", cx), r#"("motion.word_forward" nil)"#);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!shown("which-key", cx));
    assert_eq!(text(&ws, cx), "one\ntwo\nthree\n");

    // Not while text is typed, though a key is held back there too.
    lisp(r#"(bind 'insert "jk" "insert.escape")"#, cx);
    cx.simulate_keystrokes("i");
    cx.simulate_input("j");
    wait(1000, cx);
    assert!(!shown("which-key", cx));
    cx.simulate_input("k");
    cx.run_until_parked();
    assert_eq!(mode(&ws, cx), Mode::Normal);
    assert_eq!(text(&ws, cx), "one\ntwo\nthree\n");

    // A panel with the keyboard has its keys listed as an editor has.
    cx.simulate_keystrokes("space e");
    cx.run_until_parked();
    assert!(shown("tree", cx));
    cx.simulate_keystrokes("j g");
    wait(300, cx);
    assert!(shown("which-key", cx));
    assert_eq!(listed("g", cx), r#"("Select the first entry" nil)"#);
    cx.simulate_keystrokes("g");
    cx.run_until_parked();
    assert!(!shown("which-key", cx));
    assert_eq!(lisp("tree-selected", cx), "0");
}

#[gpui::test]
fn a_help_key_lists_every_key_at_once(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n"), ("b.txt", "b\n"), ("c.txt", "c\n")]);
    let help = r#"(which-key-help-key 'tree "?")
                  (which-key-help-key 'dired "?")"#;
    let (ws, cx) = open_with(&[TREE, WHICH_KEY, DIRED, help], &project, &["a.txt"], cx);
    let listed = |key: &str, cx: &mut VisualTestContext| {
        let find = format!(
            r#"(let ((item (car (filter (fn (item) (= (get item :key) "{key}"))
                                        which-key-items))))
                 (list (get item :label) (get item :group)))"#
        );
        lisp(&find, cx)
    };

    // In a listing: up without waiting, with the listing's keys, groups
    // and all.
    cx.simulate_keystrokes("space -");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "a.txt\nb.txt\nc.txt\n");
    cx.simulate_keystrokes("?");
    cx.run_until_parked();
    assert!(shown("which-key", cx));
    assert_eq!(lisp("which-key-typed", cx), "\"?\"");
    assert_eq!(listed("q", cx), r#"("Close the listing" nil)"#);
    assert_eq!(listed("*", cx), r#"(nil "+6 keys")"#);
    // The key typed then does what it does in the listing, and the list
    // goes.
    cx.simulate_keystrokes("m");
    cx.run_until_parked();
    assert!(!shown("which-key", cx));
    assert_eq!(cursor(&ws, cx).0, 2);
    assert_eq!(
        lisp(r#"(dired-mark-of (car dired-states) "a.txt")"#, cx),
        "\"*\""
    );
    // So does a key of a group.
    cx.simulate_keystrokes("? * !");
    cx.run_until_parked();
    assert!(!shown("which-key", cx));
    assert_eq!(
        lisp(r#"(dired-mark-of (car dired-states) "a.txt")"#, cx),
        "nil"
    );
    // A key that is none of the listing's does what it does without `?`:
    // it is not searched for backwards, as vim's `?` would.
    cx.simulate_keystrokes("? j");
    cx.run_until_parked();
    assert!(!shown("which-key", cx));
    assert_eq!(mode(&ws, cx), Mode::Normal);
    assert_eq!(cursor(&ws, cx).0, 3);
    assert_eq!(text(&ws, cx), "a.txt\nb.txt\nc.txt\n");
    cx.simulate_keystrokes("k");
    // Escape gives up, and the listing is as it was.
    cx.simulate_keystrokes("?");
    cx.run_until_parked();
    assert!(shown("which-key", cx));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!shown("which-key", cx));
    assert_eq!(cursor(&ws, cx).0, 2);
    assert_eq!(mode(&ws, cx), Mode::Normal);

    // In the tree, the same.
    cx.simulate_keystrokes("space e");
    cx.run_until_parked();
    assert_eq!(eval_here(&ws, "(panel-focused? 'tree)", cx), "true");
    cx.simulate_keystrokes("?");
    cx.run_until_parked();
    assert!(shown("which-key", cx));
    assert_eq!(listed("G", cx), r#"("Select the last entry" nil)"#);
    cx.simulate_keystrokes("G");
    cx.run_until_parked();
    assert!(!shown("which-key", cx));
    assert_eq!(lisp("tree-selected", cx), "2");
    // Escape gives up the key, and leaves the tree as it is.
    cx.simulate_keystrokes("? escape");
    cx.run_until_parked();
    assert!(!shown("which-key", cx));
    assert_eq!(eval_here(&ws, "(panel-focused? 'tree)", cx), "true");
    assert_eq!(lisp("tree-selected", cx), "2");
}

/// The line of the tab being edited that is `line`, counted from 1: the
/// first one, or the first after the line that is `after`. A line that
/// has columns or keys at its right is the words at its left, the columns
/// two spaces or more after them.
fn line_of(
    ws: &Entity<Workspace>,
    after: Option<&str>,
    line: &str,
    cx: &mut VisualTestContext,
) -> Option<usize> {
    let text = text(ws, cx);
    let lines: Vec<&str> = text.lines().collect();
    let from = match after {
        Some(after) => lines.iter().position(|other| is_line(other, after))? + 1,
        None => 0,
    };
    let at = lines[from..]
        .iter()
        .position(|other| is_line(other, line))?;
    Some(from + at + 1)
}

/// Whether a line of a laid-out tab is `line`, with what is at its right.
fn is_line(other: &str, line: &str) -> bool {
    other
        .strip_prefix(line)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with("  "))
}

/// The lines of a laid-out tab without what is at their right: their words
/// up to two spaces.
fn left_sides(text: &str) -> String {
    text.lines()
        .map(|line| match line.find("  ") {
            // Indented: what is at the right starts after the indent.
            Some(0) => {
                let words = line.trim_start();
                let indent = line.len() - words.len();
                let end = words.find("  ").map_or(line.len(), |at| indent + at);
                &line[..end]
            }
            Some(at) => &line[..at],
            None => line,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Put the cursor on that line of the git tab.
fn git_goto(ws: &Entity<Workspace>, after: Option<&str>, line: &str, cx: &mut VisualTestContext) {
    let Some(at) = line_of(ws, after, line, cx) else {
        panic!("no line {line:?} in\n{}", text(ws, cx));
    };
    eval_here(ws, &format!("(set-cursor {at} 1)"), cx);
    assert_eq!(cursor(ws, cx).0, at);
}

/// Whether the tab being edited has that line.
fn has_line(ws: &Entity<Workspace>, line: &str, cx: &mut VisualTestContext) -> bool {
    line_of(ws, None, line, cx).is_some()
}

/// A diff in a wide tab is side by side: a line beside the line it became,
/// nothing beside one taken out or put in, and the keys stage a row's
/// changes and no others.
#[gpui::test]
fn shows_a_diff_side_by_side(cx: &mut TestAppContext) {
    let comments: String = (4..=15).map(|n| format!("// {n}\n")).collect();
    let base = format!("fn one() -> i32 {{\n    1\n}}\n{comments}fn two() -> i32 {{\n    2\n}}\n");
    let project = Project::new(&[("a.rs", base.as_str())]);
    project.git_init();
    project.git(&["add", "-A"]);
    project.git(&["commit", "-q", "-m", "first"]);
    let changed = base
        .replace("    1\n", "    10\n")
        .replace("// 15\n", "")
        .replace("    2\n", "    20\n")
        + "fn three() {}\n";
    fs::write(project.path("a.rs"), &changed).unwrap();
    let staged = || {
        let out = Command::new("git")
            .arg("-C")
            .arg(&project.0)
            .args(["show", ":a.rs"])
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap()
    };

    let (ws, cx) = open_with(&[GIT, "(set! git-side-delay 0)"], &project, &["a.rs"], cx);
    let side_tab = format!("\"git side: {}\"", project.0.display());
    let busy = format!("(git-of \"{}\" :busy)", project.0.display());
    let settled = |cx: &mut VisualTestContext| lisp(&busy, cx) == "nil";
    cx.simulate_keystrokes("space g");
    assert!(wait_for(cx, |cx| has_line(&ws, "Changes (1)", cx)));
    eval_here(&ws, "(run \"workspace.pane_right\")", cx);
    assert_eq!(eval_here(&ws, "(scratch-name)", cx), side_tab);
    assert!(wait_for(cx, |cx| text(&ws, cx).contains("fn three")));

    // Each row: the line as it was, the bar, the line as it is, a number
    // before each.
    let row = |has: &str, cx: &mut VisualTestContext| {
        let all = text(&ws, cx);
        let at = all.lines().position(|line| line.contains(has));
        let at = at.unwrap_or_else(|| panic!("no {has:?} in {all}"));
        (at + 1, all.lines().nth(at).unwrap().trim_end().to_string())
    };
    let halves = |line: &str| {
        let (old, new) = line.split_once('│').unwrap();
        let words = |half: &str| half.split_whitespace().collect::<Vec<_>>().join(" ");
        (words(old), words(new))
    };
    assert_eq!(halves(&row("    10", cx).1), ("2 1".into(), "2 10".into()));
    assert_eq!(halves(&row("// 15", cx).1), ("15 // 15".into(), "".into()));
    assert_eq!(
        halves(&row("fn three", cx).1),
        ("".into(), "18 fn three() {}".into())
    );
    assert_eq!(
        halves(&row("fn two", cx).1),
        ("16 fn two() -> i32 {".into(), "15 fn two() -> i32 {".into())
    );

    // In colors: those of the syntax, and over them those of the change.
    let spans = ws.read_with(cx, |ws, cx| {
        ws.active_editor()
            .unwrap()
            .read(cx)
            .decoration_spans("render-view")
    });
    assert!(spans.iter().any(|(_, color, _)| *color), "{spans:?}");
    assert!(spans.iter().any(|(_, _, bg)| *bg), "{spans:?}");

    // ]h and [h go from hunk to hunk.
    eval_here(&ws, "(set-cursor 1 1)", cx);
    cx.simulate_keystrokes("] h");
    let first = eval_here(&ws, "(car (cursor))", cx);
    assert!(
        text(&ws, cx)
            .lines()
            .nth(first.parse::<usize>().unwrap() - 1)
            .unwrap()
            .contains("@@ -1,")
    );
    cx.simulate_keystrokes("] h");
    let second = eval_here(&ws, "(car (cursor))", cx);
    assert!(second.parse::<usize>().unwrap() > first.parse::<usize>().unwrap());
    cx.simulate_keystrokes("[ h");
    assert_eq!(eval_here(&ws, "(car (cursor))", cx), first);

    // With a row selected, s stages what is on it: a line and what it
    // became, not the rest of its hunk.
    let (line, _) = row("    20", cx);
    eval_here(&ws, &format!("(set-cursor {line} 1)"), cx);
    cx.simulate_keystrokes("shift-v s");
    let some = base.replace("    2\n", "    20\n");
    assert!(wait_for(cx, |_| staged() == some), "{}", staged());
    assert!(wait_for(cx, settled));
    // The diff is still from HEAD: the row is as it was, its hunk's box
    // half checked now.
    assert!(wait_for(cx, |cx| text(&ws, cx).contains("[-] @@")));
    assert_eq!(
        halves(&row("    20", cx).1),
        ("17 2".into(), "16 20".into())
    );
    // And a line taken out, alone on its row.
    let (line, _) = row("// 15", cx);
    eval_here(&ws, &format!("(set-cursor {line} 1)"), cx);
    cx.simulate_keystrokes("shift-v s");
    let some = some.replace("// 15\n", "");
    assert!(wait_for(cx, |_| staged() == some), "{}", staged());
    assert!(wait_for(cx, settled));
    // Without, the rest of the hunk.
    let (line, _) = row("fn three", cx);
    eval_here(&ws, &format!("(set-cursor {line} 1)"), cx);
    cx.simulate_keystrokes("s");
    let some = some + "fn three() {}\n";
    assert!(wait_for(cx, |_| staged() == some), "{}", staged());
    assert!(wait_for(cx, settled));

    // A commit's changes, side by side too: o opens the file at the
    // cursor's line.
    eval_here(&ws, "(run \"workspace.pane_left\")", cx);
    let commit = text(&ws, cx)
        .lines()
        .collect::<Vec<_>>()
        .iter()
        .rposition(|line| line.contains(" first"))
        .unwrap();
    eval_here(&ws, &format!("(set-cursor {} 1)", commit + 1), cx);
    cx.simulate_keystrokes("enter");
    assert!(wait_for(cx, |cx| eval_here(&ws, "(scratch-name)", cx)
        .starts_with("\"commit ")));
    assert!(wait_for(cx, |cx| text(&ws, cx).contains("│")));
    let (line, shown) = row("fn two", cx);
    assert_eq!(halves(&shown), ("".into(), "16 fn two() -> i32 {".into()));
    eval_here(&ws, &format!("(set-cursor {line} 1)"), cx);
    cx.simulate_keystrokes("o");
    cx.run_until_parked();
    assert_eq!(eval_here(&ws, "(scratch-name)", cx), "nil");
    assert_eq!(eval_here(&ws, "(car (cursor))", cx), "16");
}

/// A file's diff shown under it in the git tab is side by side too, and
/// its keys stage and unstage there as in a diff as git writes it.
#[gpui::test]
fn stages_from_a_diff_side_by_side_in_the_git_tab(cx: &mut TestAppContext) {
    let long: String = (1..=20).map(|n| format!("line {n}\n")).collect();
    let project = Project::new(&[("a.txt", long.as_str())]);
    project.git_init();
    project.git(&["add", "-A"]);
    project.git(&["commit", "-q", "-m", "first"]);
    let both = long
        .replace("line 2\n", "line TWO\n")
        .replace("line 19\n", "line NINETEEN\n");
    fs::write(project.path("a.txt"), &both).unwrap();
    let staged = || {
        let out = Command::new("git")
            .arg("-C")
            .arg(&project.0)
            .args(["show", ":a.txt"])
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap()
    };
    let (ws, cx) = open_with(&[GIT, NO_SIDE], &project, &["a.txt"], cx);
    let busy = format!("(git-of \"{}\" :busy)", project.0.display());
    let settled = |cx: &mut VisualTestContext| lisp(&busy, cx) == "nil";
    let row_of = |has: &str, cx: &mut VisualTestContext| {
        text(&ws, cx)
            .lines()
            .position(|line| line.contains(has))
            .map(|at| at + 1)
    };

    cx.simulate_keystrokes("space g");
    assert!(wait_for(cx, |cx| has_line(&ws, "Changes (1)", cx)));
    git_goto(&ws, None, "[ ] M a.txt", cx);
    cx.simulate_keystrokes("tab");
    assert!(wait_for(cx, |cx| row_of("line TWO", cx).is_some()));
    let shown = text(&ws, cx);
    let row = shown
        .lines()
        .find(|line| line.contains("line TWO"))
        .unwrap();
    assert!(row.contains("line 2 ") && row.contains('│'), "{shown}");
    // Each hunk's line has its box.
    let boxes = |shown: &str| -> Vec<String> {
        shown
            .lines()
            .filter(|line| line.contains(" @@ -"))
            .map(|line| line.trim().get(..3).unwrap_or_default().to_string())
            .collect()
    };
    assert_eq!(boxes(&shown), ["[ ]", "[ ]"], "{shown}");

    // s on a row stages its hunk, and no other: its box is checked.
    let at = row_of("line TWO", cx).unwrap();
    eval_here(&ws, &format!("(set-cursor {at} 1)"), cx);
    cx.simulate_keystrokes("s");
    assert!(wait_for(cx, |_| staged() == long.replace("line 2\n", "line TWO\n")));
    assert!(wait_for(cx, settled));
    assert!(wait_for(cx, |cx| has_line(&ws, "[-] M a.txt", cx)));
    let shown = text(&ws, cx);
    assert_eq!(boxes(&shown), ["[x]", "[ ]"], "{shown}");

    // u on the row unstages it again.
    let at = row_of("line TWO", cx).unwrap();
    eval_here(&ws, &format!("(set-cursor {at} 1)"), cx);
    cx.simulate_keystrokes("u");
    assert!(wait_for(cx, |_| staged() == long));
    assert!(wait_for(cx, settled));
}

/// A pane at the right of the git tab shows what its cursor is on, and its
/// keys stage from there.
#[gpui::test]
fn shows_what_the_cursor_is_on_beside_the_git_tab(cx: &mut TestAppContext) {
    let long: String = (1..=20).map(|n| format!("line {n}\n")).collect();
    let project = Project::new(&[("a.txt", long.as_str()), ("b.txt", "b\n")]);
    project.git_init();
    project.git(&["add", "-A"]);
    project.git(&["commit", "-q", "-m", "first"]);
    let changed = long
        .replace("line 2\n", "line TWO\n")
        .replace("line 19\n", "line NINETEEN\n");
    fs::write(project.path("a.txt"), &changed).unwrap();
    fs::write(project.path("b.txt"), "b\nbee\n").unwrap();
    let staged = || {
        let out = Command::new("git")
            .arg("-C")
            .arg(&project.0)
            .args(["show", ":a.txt"])
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap()
    };

    let (ws, cx) = open_with(
        &[GIT, UNIFIED, "(set! git-side-delay 0)"],
        &project,
        &["a.txt"],
        cx,
    );
    let tab = format!("\"git: {}\"", project.0.display());
    let side_tab = format!("\"git side: {}\"", project.0.display());
    let busy = format!("(git-of \"{}\" :busy)", project.0.display());
    let settled = |cx: &mut VisualTestContext| lisp(&busy, cx) == "nil";
    let side =
        |cx: &mut VisualTestContext| eval_here(&ws, "(with-pane 1 (fn () (buffer-text)))", cx);

    // The tab opens with a pane at its right, the keys staying in the tab,
    // and that pane shows the diff of the file the cursor is on.
    cx.simulate_keystrokes("space g");
    assert!(wait_for(cx, |cx| has_line(&ws, "Changes (2)", cx)));
    assert_eq!(eval_here(&ws, "(length (panes))", cx), "2");
    assert_eq!(eval_here(&ws, "(scratch-name)", cx), tab);
    assert_eq!(
        eval_here(&ws, "(get (nth 1 (panes)) :scratch)", cx),
        side_tab
    );
    assert!(wait_for(cx, |cx| side(cx).starts_with("\"[ ] a.txt\\n")));
    let shown = side(cx);
    assert!(shown.contains("\\n  +line TWO\\n"), "{shown}");
    assert!(shown.contains("\\n  +line NINETEEN\\n"), "{shown}");

    // It follows the cursor: another file, then a commit.
    cx.simulate_keystrokes("j");
    assert!(wait_for(cx, |cx| side(cx).starts_with("\"[ ] b.txt\\n")));
    assert!(side(cx).contains("\\n  +bee\\n"), "{}", side(cx));
    let commit = text(&ws, cx)
        .lines()
        .collect::<Vec<_>>()
        .iter()
        .rposition(|line| line.contains(" first"))
        .unwrap();
    eval_here(&ws, &format!("(set-cursor {} 1)", commit + 1), cx);
    // Of a commit, its message and the files it changed.
    assert!(wait_for(cx, |cx| side(cx).starts_with("\"commit ")));
    assert!(
        wait_for(cx, |cx| side(cx)
            .contains("\\nfirst\\n\\nA a.txt\\nA b.txt")),
        "{}",
        side(cx)
    );
    git_goto(&ws, None, "[ ] M a.txt", cx);
    assert!(wait_for(cx, |cx| side(cx).starts_with("\"[ ] a.txt\\n")));

    // In it, s stages the hunk the cursor is in and no other; the pane
    // shows what is left.
    eval_here(&ws, "(run \"workspace.pane_right\")", cx);
    assert_eq!(eval_here(&ws, "(scratch-name)", cx), side_tab);
    let at = text(&ws, cx)
        .lines()
        .position(|line| line == "  +line TWO")
        .unwrap();
    eval_here(&ws, &format!("(set-cursor {} 1)", at + 1), cx);
    // Its text is git's: a is not for typing, and what vim's keys change
    // anyway is drawn again before s goes by it.
    cx.simulate_keystrokes("a");
    assert_eq!(mode(&ws, cx), Mode::Normal);
    cx.simulate_keystrokes("> >");
    assert!(text(&ws, cx).contains("    +line TWO"), "{}", text(&ws, cx));
    cx.simulate_keystrokes("s");
    assert!(wait_for(cx, |_| staged() == long.replace("line 2\n", "line TWO\n")));
    assert!(wait_for(cx, settled));
    // What is shown is still every change from HEAD: the hunk's box is
    // checked, and the file's half.
    assert!(wait_for(cx, |cx| text(&ws, cx).starts_with("[-] a.txt\n")));
    let boxes: Vec<String> = text(&ws, cx)
        .lines()
        .filter(|line| line.contains(" @@ -"))
        .map(|line| line.trim().get(..3).unwrap_or_default().to_string())
        .collect();
    assert_eq!(boxes, ["[x]", "[ ]"], "{}", text(&ws, cx));
    assert!(text(&ws, cx).contains("  +line TWO\n"), "{}", text(&ws, cx));
    assert_eq!(eval_here(&ws, "(scratch-name)", cx), side_tab);

    // q closes the pane, and the keys go back to the tab.
    cx.simulate_keystrokes("q");
    cx.run_until_parked();
    assert_eq!(eval_here(&ws, "(length (panes))", cx), "1");
    assert_eq!(eval_here(&ws, "(scratch-name)", cx), tab);

    // space g closes the tab and the pane with it.
    cx.simulate_keystrokes("space g");
    cx.run_until_parked();
    cx.simulate_keystrokes("space g");
    assert!(wait_for(cx, |cx| eval_here(&ws, "(length (panes))", cx) == "2"));
    assert!(wait_for(cx, |cx| side(cx).starts_with("\"[-] a.txt\\n")));
    cx.simulate_keystrokes("space g");
    cx.run_until_parked();
    assert_eq!(eval_here(&ws, "(length (panes))", cx), "1");
    assert_eq!(tab_titles(&ws, cx), ["a.txt"]);

    // Closed some other way, it takes the pane with it too.
    cx.simulate_keystrokes("space g");
    assert!(wait_for(cx, |cx| eval_here(&ws, "(length (panes))", cx) == "2"));
    assert!(wait_for(cx, |cx| eval_here(&ws, "(scratch-name)", cx) == tab));
    eval_here(&ws, "(run \"workspace.close_tab\")", cx);
    cx.run_until_parked();
    assert_eq!(eval_here(&ws, "(length (panes))", cx), "1");
}

#[gpui::test]
fn stages_and_commits_from_the_git_tab(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n")]);
    project.git_init();
    project.git(&["add", "-A"]);
    project.git(&["commit", "-q", "-m", "first"]);
    fs::write(project.path("a.txt"), "one\ntwo\n").unwrap();
    fs::write(project.path("new.txt"), "new\n").unwrap();
    let repo = med_git::Repo::discover(&project.0).unwrap();
    let code = |name: &str| {
        let status = repo.status().unwrap();
        status
            .iter()
            .find(|file| file.path == name)
            .map(|f| f.code())
    };

    let (ws, cx) = open_with(&[GIT, NO_SIDE, UNIFIED], &project, &["a.txt"], cx);
    let tab = format!("git: {}", project.0.display());
    // Nothing is going on, and nothing is waiting to be drawn.
    let busy = format!("(git-of \"{}\" :busy)", project.0.display());
    let settled = |cx: &mut VisualTestContext| lisp(&busy, cx) == "nil";

    // space g opens the repository as text, the cursor on the first file.
    cx.simulate_keystrokes("space g");
    assert!(wait_for(cx, |cx| has_line(&ws, "Changes (2)", cx)));
    assert_eq!(tab_titles(&ws, cx), ["a.txt", tab.as_str()]);
    let shown = text(&ws, cx);
    let left = left_sides(&shown);
    assert!(
        left.starts_with(
            "main\n\nChanges (2)\n[ ] M a.txt\n[ ] ? new.txt\n\nBranches (1)\n* main\n"
        ),
        "{shown}"
    );
    assert!(left.contains("\nCommits (1)\n"), "{shown}");
    assert!(left.trim_end().ends_with(" first"), "{shown}");
    assert_eq!(cursor(&ws, cx), (4, 1));
    assert_eq!(mode(&ws, cx), Mode::Normal);
    // The keys are at the right of each heading, and who made a commit
    // and when at the right of the commit, in a column with the others'.
    let lines: Vec<&str> = shown.lines().collect();
    assert!(lines[2].ends_with("cc commit"), "{shown}");
    let commit = lines.iter().find(|line| line.contains(" first")).unwrap();
    assert!(commit.ends_with(" ago"), "{shown}");
    assert!(commit.contains("  Test "), "{shown}");

    // tab shows the file's diff under it, from HEAD, a box on each hunk;
    // and tab again hides it.
    cx.simulate_keystrokes("tab");
    assert!(wait_for(cx, |cx| has_line(&ws, "  +two", cx)));
    assert!(has_line(&ws, "  [ ] @@ -1 +1,2 @@", cx));
    assert_eq!(cursor(&ws, cx), (4, 1));
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    assert!(!has_line(&ws, "  +two", cx));

    // s stages the file the cursor is on: its box is checked, and the
    // cursor stays on it.
    cx.simulate_keystrokes("s");
    assert!(wait_for(cx, |cx| has_line(&ws, "[x] M a.txt", cx)));
    assert_eq!(code("a.txt").as_deref(), Some("M "));
    assert!(wait_for(cx, settled));
    assert_eq!(cursor(&ws, cx), (4, 1));
    // u takes it back; - checks the box, and unchecks it.
    cx.simulate_keystrokes("u");
    assert!(wait_for(cx, |cx| has_line(&ws, "[ ] M a.txt", cx)));
    assert_eq!(code("a.txt").as_deref(), Some(" M"));
    assert!(wait_for(cx, settled));
    cx.simulate_keystrokes("-");
    assert!(wait_for(cx, |cx| has_line(&ws, "[x] M a.txt", cx)));
    assert!(wait_for(cx, settled));
    cx.simulate_keystrokes("-");
    assert!(wait_for(cx, |cx| has_line(&ws, "[ ] M a.txt", cx)));
    assert!(wait_for(cx, settled));
    // S stages them all.
    cx.simulate_keystrokes("shift-s");
    assert!(wait_for(cx, |cx| has_line(&ws, "[x] A new.txt", cx)));
    assert!(has_line(&ws, "[x] M a.txt", cx));
    assert!(wait_for(cx, settled));
    // An edit is none of git's keys, and the text is as git has it.
    cx.simulate_keystrokes("d d");
    cx.run_until_parked();
    assert!(message(&ws, cx).contains("not to be edited"));
    assert!(has_line(&ws, "[x] A new.txt", cx));

    // cc opens the message as text in a pane below: as many lines as it
    // takes, and :w commits.
    cx.simulate_keystrokes("c c");
    cx.run_until_parked();
    assert_eq!(eval_here(&ws, "(length (panes))", cx), "2");
    let empty = "# [ ] amend: :w commits what is staged (ca in the tab switches it)\n\n\
                 # Lines that start with # are left out; q in the tab closes this too.\n";
    assert_eq!(text(&ws, cx), empty);
    assert_eq!(cursor(&ws, cx), (2, 1));
    cx.simulate_keystrokes("i");
    cx.simulate_input("second commit");
    cx.simulate_keystrokes("enter enter");
    cx.simulate_input("with a body");
    cx.simulate_keystrokes("escape : w enter");
    assert!(wait_for(cx, |_| repo.log(None, 10).unwrap().len() == 2));
    assert_eq!(
        repo.message("HEAD").unwrap(),
        "second commit\n\nwith a body"
    );
    // The pane stays, empty again for the next; the tab has the new
    // commit.
    assert!(wait_for(cx, |cx| text(&ws, cx) == empty));
    assert_eq!(eval_here(&ws, "(modified?)", cx), "false");
    assert_eq!(eval_here(&ws, "(length (panes))", cx), "2");
    eval_here(&ws, "(run \"workspace.pane_up\")", cx);
    assert!(wait_for(cx, |cx| has_line(&ws, "Commits (2)", cx)));
    assert_eq!(tab_titles(&ws, cx), ["a.txt", tab.as_str()]);
    assert!(has_line(&ws, "Nothing changed", cx));
    assert!(wait_for(cx, settled));

    // cc goes to the pane, with no message in it; with nothing staged,
    // :w commits nothing.
    cx.simulate_keystrokes("c c");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), empty);
    cx.simulate_keystrokes("i");
    cx.simulate_input("third");
    cx.simulate_keystrokes("escape : w enter");
    cx.run_until_parked();
    assert!(message(&ws, cx).starts_with("Nothing is staged"));
    assert_eq!(repo.log(None, 10).unwrap().len(), 2);
    // q in the tab closes the pane too, its message kept for the next
    // time.
    eval_here(&ws, "(run \"workspace.pane_up\")", cx);
    cx.simulate_keystrokes("q");
    cx.run_until_parked();
    assert_eq!(eval_here(&ws, "(length (panes))", cx), "1");
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));
    cx.simulate_keystrokes("space g");
    assert!(wait_for(cx, |cx| has_line(&ws, "Nothing changed", cx)));
    assert!(wait_for(cx, settled));
    fs::write(project.path("b.txt"), "b\n").unwrap();
    eval_here(&ws, "(run \"workspace.sync\")", cx);
    assert!(wait_for(cx, |cx| has_line(&ws, "[ ] ? b.txt", cx)));
    git_goto(&ws, None, "[ ] ? b.txt", cx);
    cx.simulate_keystrokes("s");
    assert!(wait_for(cx, |cx| has_line(&ws, "[x] A b.txt", cx)));
    assert!(wait_for(cx, settled));
    cx.simulate_keystrokes("c c");
    cx.run_until_parked();
    assert_eq!(eval_here(&ws, "(length (panes))", cx), "2");
    assert!(text(&ws, cx).contains("\nthird\n"), "{}", text(&ws, cx));
    cx.simulate_keystrokes("escape : w enter");
    assert!(wait_for(cx, |_| repo.log(None, 10).unwrap().len() == 3));
    assert_eq!(repo.message("HEAD").unwrap(), "third");
    assert!(wait_for(cx, |cx| text(&ws, cx) == empty));
    eval_here(&ws, "(run \"workspace.pane_up\")", cx);
    assert!(wait_for(cx, settled));

    // cb asks for a name, makes the branch and goes to it.
    cx.simulate_keystrokes("c b");
    cx.run_until_parked();
    assert!(shown_panel("git-prompt", cx));
    cx.simulate_input("feature");
    cx.simulate_keystrokes("enter");
    assert!(wait_for(cx, |cx| has_line(&ws, "* feature", cx)));
    assert_eq!(repo.head().unwrap().name, "feature");
    assert!(!shown_panel("git-prompt", cx));
    assert!(wait_for(cx, settled));

    // x asks before it deletes a branch, and an n leaves it be.
    git_goto(&ws, None, "  main", cx);
    cx.simulate_keystrokes("x");
    cx.run_until_parked();
    assert!(shown_panel("git-confirm", cx));
    assert_eq!(
        lisp("(get git-asking :text)", cx),
        "\"Delete the branch main?\""
    );
    cx.simulate_keystrokes("n");
    cx.run_until_parked();
    assert!(!shown_panel("git-confirm", cx));
    assert_eq!(repo.branches().unwrap().len(), 2);
    cx.simulate_keystrokes("x y");
    assert!(wait_for(cx, |cx| has_line(&ws, "Branches (1)", cx)));
    assert_eq!(repo.branches().unwrap().len(), 1);
    assert!(wait_for(cx, settled));

    // What changes on disk shows once the editor has read it again.
    fs::write(project.path("a.txt"), "one\ntwo\nthree\n").unwrap();
    eval_here(&ws, "(run \"workspace.sync\")", cx);
    assert!(wait_for(cx, |cx| has_line(&ws, "[ ] M a.txt", cx)));

    // q closes the tab, back to the file; space g closes it too.
    cx.simulate_keystrokes("q");
    cx.run_until_parked();
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));
    cx.simulate_keystrokes("shift-g");
    assert_eq!(cursor(&ws, cx), (3, 1));
    cx.simulate_keystrokes("space g");
    assert!(wait_for(cx, |cx| has_line(&ws, "Changes (1)", cx)));
    cx.simulate_keystrokes("space g");
    cx.run_until_parked();
    assert_eq!(tab_titles(&ws, cx), ["a.txt"]);
}

/// The changed files are a tree of their folders, each with a box that
/// says what of it is staged; - checks and unchecks a folder's at once.
/// The log lists every branch's commits after the lines of their graph,
/// reads more of them as the cursor gets to the last, lists only some by
/// the F keys, and beside it shows a commit's message and files.
#[gpui::test]
fn lists_commits_with_a_graph_in_the_git_tab(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n")]);
    project.git_init();
    project.git(&["add", "-A"]);
    project.git(&["commit", "-q", "-m", "first"]);
    project.git(&["checkout", "-q", "-b", "feature"]);
    fs::write(project.path("b.txt"), "b\n").unwrap();
    project.git(&["add", "-A"]);
    project.git(&["commit", "-q", "-m", "feature work"]);
    project.git(&["checkout", "-q", "main"]);
    fs::write(project.path("c.txt"), "c\n").unwrap();
    project.git(&["add", "-A"]);
    project.git(&["commit", "-q", "-m", "main work"]);
    project.git(&["merge", "-q", "--no-ff", "-m", "merge feature", "feature"]);
    fs::create_dir_all(project.path("docs")).unwrap();
    fs::write(project.path("docs/說明.md"), "中文\n").unwrap();
    project.git(&["add", "-A"]);
    project.git(&[
        "commit",
        "-q",
        "--author",
        "Ada <ada@example.invalid>",
        "-m",
        "docs",
    ]);

    let (ws, cx) = open_with(
        &[
            GIT,
            UNIFIED,
            "(set! git-side-delay 0)",
            "(set! git-log-limit 2)",
            "(set! git-log-most 3)",
        ],
        &project,
        &["a.txt"],
        cx,
    );
    let root = project.0.display().to_string();
    let commits = |cx: &mut VisualTestContext| -> Vec<String> {
        text(&ws, cx)
            .lines()
            .skip_while(|line| !line.starts_with("Commits"))
            .take_while(|line| !line.is_empty())
            .map(|line| line.trim_end().to_string())
            .collect()
    };
    let heading = |cx: &mut VisualTestContext| -> String {
        commits(cx)
            .first()
            .map_or(String::new(), |line| left_sides(line).to_string())
    };
    let row = |cx: &mut VisualTestContext, subject: &str| -> String {
        commits(cx)
            .into_iter()
            .find(|line| line.contains(subject))
            .unwrap_or_default()
    };

    cx.simulate_keystrokes("space g");
    assert!(
        wait_for(cx, |cx| heading(cx) == "Commits (2+)"),
        "{}",
        text(&ws, cx)
    );
    assert!(row(cx, " docs").starts_with("●   "), "{:?}", commits(cx));
    assert!(
        row(cx, "merge feature").starts_with("●─╮ "),
        "{:?}",
        commits(cx)
    );
    // Each lane in its color: the merged branch's is the next.
    let lanes = format!("(get (nth 1 (git-of \"{root}\" :commits)) :lanes)");
    assert_eq!(lisp(&lanes, cx), "((0 1 0) (1 3 1))");

    // On the last, the next are read: past the most, the first go.
    let last = |cx: &mut VisualTestContext| {
        let lines = commits(cx);
        lines.last().unwrap().clone()
    };
    let goto_last = |cx: &mut VisualTestContext| {
        let line = last(cx);
        let at = text(&ws, cx)
            .lines()
            .position(|other| other.trim_end() == line)
            .unwrap();
        eval_here(&ws, &format!("(set-cursor {} 1)", at + 1), cx);
    };
    goto_last(cx);
    assert!(
        wait_for(cx, |cx| heading(cx) == "Commits (2–4)"),
        "{:?}",
        commits(cx)
    );
    goto_last(cx);
    assert!(
        wait_for(cx, |cx| heading(cx) == "Commits (4–5)"),
        "{:?}",
        commits(cx)
    );
    // The rows are as they are with none left out: main's lane comes in
    // from above, and joins the first commit.
    assert!(
        row(cx, "main work").starts_with("● │ "),
        "{:?}",
        commits(cx)
    );
    assert!(row(cx, " first").starts_with("●─╯ "), "{:?}", commits(cx));

    // F lists only some: by an author there are no lines to draw.
    git_goto(&ws, None, &heading(cx), cx);
    cx.simulate_keystrokes("F a");
    cx.run_until_parked();
    assert!(shown_panel("git-prompt", cx));
    cx.simulate_input("Ada");
    cx.simulate_keystrokes("enter");
    assert!(
        wait_for(cx, |cx| heading(cx) == "Commits (1, author: Ada)"),
        "{:?}",
        commits(cx)
    );
    assert!(row(cx, " docs").starts_with("● "), "{:?}", commits(cx));
    assert_eq!(
        cursor(&ws, cx).0,
        line_of(&ws, None, &heading(cx), cx).unwrap()
    );
    cx.simulate_keystrokes("F c");
    assert!(
        wait_for(cx, |cx| heading(cx) == "Commits (2+)"),
        "{:?}",
        commits(cx)
    );
    // By a path, then of a branch too.
    git_goto(&ws, None, &heading(cx), cx);
    cx.simulate_keystrokes("F p");
    cx.run_until_parked();
    cx.simulate_input("b.txt");
    cx.simulate_keystrokes("enter");
    assert!(
        wait_for(cx, |cx| heading(cx) == "Commits (1, path: b.txt)"),
        "{:?}",
        commits(cx)
    );
    cx.simulate_keystrokes("F t");
    cx.run_until_parked();
    cx.simulate_input("zzz");
    cx.simulate_keystrokes("enter");
    assert!(
        wait_for(cx, |cx| heading(cx)
            == "Commits (0, path: b.txt, text: zzz)"),
        "{:?}",
        commits(cx)
    );
    assert!(has_line(
        &ws,
        "No commit is like that: Fc lists them all",
        cx
    ));
    cx.simulate_keystrokes("F c");
    assert!(
        wait_for(cx, |cx| heading(cx) == "Commits (2+)"),
        "{:?}",
        commits(cx)
    );
    cx.simulate_keystrokes("F c");
    cx.run_until_parked();
    assert_eq!(
        ws.read_with(cx, |ws, _| ws.message.clone()).as_deref(),
        Some("The commits are not filtered: Fa, Fp, Ft and Fb filter them")
    );

    // On a branch, Fb has its name written already.
    git_goto(&ws, None, "  feature", cx);
    cx.simulate_keystrokes("F b");
    cx.run_until_parked();
    assert_eq!(
        eval_here(&ws, "(input-text 'git-prompt 'text)", cx),
        "\"feature\""
    );
    cx.simulate_keystrokes("enter");
    assert!(
        wait_for(cx, |cx| heading(cx) == "Commits (2, branch: feature)"),
        "{:?}",
        commits(cx)
    );
    assert!(
        row(cx, "feature work").starts_with("● "),
        "{:?}",
        commits(cx)
    );
    // A branch that is not there lists none, and git says why.
    git_goto(&ws, None, &heading(cx), cx);
    cx.simulate_keystrokes("F b");
    cx.run_until_parked();
    cx.simulate_input("x");
    cx.simulate_keystrokes("enter");
    assert!(
        wait_for(cx, |cx| heading(cx) == "Commits (0, branch: featurex)"),
        "{:?}",
        commits(cx)
    );
    assert!(
        message(&ws, cx).contains("featurex"),
        "{}",
        message(&ws, cx)
    );
    cx.simulate_keystrokes("F c");
    assert!(
        wait_for(cx, |cx| heading(cx) == "Commits (2+)"),
        "{:?}",
        commits(cx)
    );

    // Beside it, a commit's message and the files it changed: a merge's
    // from the branch it was made on.
    let side = |cx: &mut VisualTestContext| eval_here(&ws, "(with-pane 1 buffer-text)", cx);
    goto_last(cx);
    assert!(
        wait_for(cx, |cx| heading(cx) == "Commits (2–4)"),
        "{:?}",
        commits(cx)
    );
    let merge = row(cx, "merge feature");
    git_goto(&ws, None, &merge, cx);
    assert!(
        wait_for(cx, |cx| side(cx).contains("\\nmerge feature\\n\\nA b.txt")),
        "{}",
        side(cx)
    );
    git_goto(&ws, None, &heading(cx), cx);
    cx.simulate_keystrokes("F a");
    cx.run_until_parked();
    cx.simulate_input("Ada");
    cx.simulate_keystrokes("enter");
    assert!(
        wait_for(cx, |cx| heading(cx) == "Commits (1, author: Ada)"),
        "{:?}",
        commits(cx)
    );
    let docs = row(cx, " docs");
    git_goto(&ws, None, &docs, cx);
    assert!(
        wait_for(cx, |cx| side(cx)
            .contains("\\ndocs\\n\\n▾ docs/\\n  A 說明.md")),
        "{}",
        side(cx)
    );
    // Enter on one shows what the commit changed in it.
    eval_here(&ws, "(run \"workspace.pane_right\")", cx);
    git_goto(&ws, None, "  A 說明.md", cx);
    cx.simulate_keystrokes("enter");
    assert!(
        wait_for(cx, |cx| text(&ws, cx).contains("\n+中文")),
        "{}",
        text(&ws, cx)
    );
}

/// enter on a file with conflicts merges it in three panes: ours at the
/// left, over the tab of the repository, the file in the middle and
/// theirs at the right, following its cursor. co ct cb take a conflict
/// as a side has it, vim's other c keys still work there, and written
/// with none left, the file is marked resolved after a y.
#[gpui::test]
fn merges_a_file_in_three_panes(cx: &mut TestAppContext) {
    let base = "a1\na2\na3\na4\na5\na6\na7\na8\na9\na10\na11\n";
    let project = Project::new(&[("a.txt", base)]);
    project.git_init();
    project.git(&["config", "merge.conflictstyle", "diff3"]);
    project.git(&["add", "-A"]);
    project.git(&["commit", "-q", "-m", "base"]);
    project.git(&["checkout", "-q", "-b", "feature"]);
    let theirs = base
        .replace("a1\n", "A1 theirs\n")
        .replace("a5\n", "5 theirs\n")
        .replace("a9\n", "9 theirs\n9 more\n");
    fs::write(project.path("a.txt"), &theirs).unwrap();
    project.git(&["commit", "-q", "-am", "theirs"]);
    project.git(&["checkout", "-q", "main"]);
    let ours = base
        .replace("a5\n", "5 ours\n")
        .replace("a9\n", "9 ours\n")
        .replace("a11\n", "說明 ours\n");
    fs::write(project.path("a.txt"), &ours).unwrap();
    project.git(&["commit", "-q", "-am", "ours"]);
    let merged = Command::new("git")
        .arg("-C")
        .arg(&project.0)
        .args(["merge", "-q", "feature"])
        .output()
        .unwrap();
    assert!(!merged.status.success());

    let root = project.0.display().to_string();
    let (ws, cx) = open_with(
        &[
            GIT,
            "(set! git-side-delay 0)",
            "(set! git-merge-delay 0)",
            "(set-option 'git-gutter true)",
        ],
        &project,
        &["b.txt"],
        cx,
    );
    let panes = |cx: &mut VisualTestContext| {
        eval_here(
            &ws,
            "(map (fn (p) (or (get p :scratch) (path-name (or (get p :path) \"-\")))) (panes))",
            cx,
        )
    };
    let side_line = |pane: usize, cx: &mut VisualTestContext| {
        eval_here(
            &ws,
            &format!("(with-pane {pane} (fn () (buffer-line (car (cursor)))))"),
            cx,
        )
    };
    let line_here = |cx: &mut VisualTestContext| eval_here(&ws, "(buffer-line (car (cursor)))", cx);

    cx.simulate_keystrokes("space g");
    assert!(wait_for(cx, |cx| has_line(&ws, "Conflicts (1)", cx)));
    git_goto(&ws, None, "UU a.txt", cx);
    cx.run_until_parked();
    assert!(panes(cx).contains("git side"), "{}", panes(cx));
    cx.simulate_keystrokes("enter");
    assert!(wait_for(cx, |cx| active_file(&ws, cx) == Some(project.path("a.txt"))));
    // (Read before eval_here, which says what it gave.)
    assert_eq!(
        message(&ws, cx),
        "2 conflicts: co takes ours, ct theirs, cb both, ]n [n go to the next"
    );
    assert_eq!(panes(cx), r#"("ours: a.txt" "a.txt" "theirs: a.txt")"#);
    // On the first conflict; each side is at its lines, which a clean
    // change of the other side before them does not throw off.
    assert_eq!(line_here(cx), r#""<<<<<<< HEAD""#);
    assert!(side_line(0, cx).contains("5 ours"), "{}", side_line(0, cx));
    assert!(
        side_line(2, cx).contains("5 theirs"),
        "{}",
        side_line(2, cx)
    );
    let ours_pane = eval_here(&ws, "(with-pane 0 (fn () (buffer-text)))", cx);
    assert!(ours_pane.starts_with("\"Ours: HEAD"), "{ours_pane}");
    assert!(ours_pane.contains("說明 ours"), "{ours_pane}");
    let theirs_pane = eval_here(&ws, "(with-pane 2 (fn () (buffer-text)))", cx);
    assert!(
        theirs_pane.starts_with("\"Theirs: feature"),
        "{theirs_pane}"
    );
    // The sides are not to be edited.
    assert_eq!(
        eval_here(&ws, "(with-pane 0 (fn () (buffer-keys)))", cx),
        r#"("git-merge-side")"#
    );

    // ]n to the next: the sides follow.
    cx.simulate_keystrokes("] n");
    cx.run_until_parked();
    assert_eq!(line_here(cx), r#""<<<<<<< HEAD""#);
    assert!(side_line(0, cx).contains("9 ours"), "{}", side_line(0, cx));
    assert!(
        side_line(2, cx).contains("9 theirs"),
        "{}",
        side_line(2, cx)
    );
    cx.simulate_keystrokes("] n");
    cx.run_until_parked();
    assert_eq!(message(&ws, cx), "No conflict after this one");

    // cb takes both, ours first, and without the ancestor's lines.
    cx.simulate_keystrokes("c b");
    cx.run_until_parked();
    assert!(
        text(&ws, cx).contains("a8\n9 ours\n9 theirs\n9 more\na10\n"),
        "{}",
        text(&ws, cx)
    );
    assert_eq!(
        message(&ws, cx),
        "1 conflict: co takes ours, ct theirs, cb both, ]n [n go to the next"
    );
    // u gives the conflict back.
    cx.simulate_keystrokes("u");
    cx.run_until_parked();
    assert!(
        text(&ws, cx).contains("a8\n<<<<<<< HEAD\n9 ours\n||||||| "),
        "{}",
        text(&ws, cx)
    );
    cx.simulate_keystrokes("c o");
    cx.run_until_parked();
    assert!(
        text(&ws, cx).contains("a8\n9 ours\na10\n"),
        "{}",
        text(&ws, cx)
    );
    // Not in a conflict: said so.
    cx.simulate_keystrokes("c t");
    cx.run_until_parked();
    assert_eq!(
        message(&ws, cx),
        "The cursor is in no conflict: ]n goes to the next"
    );

    // [n back to the first, ct takes theirs.
    cx.simulate_keystrokes("[ n");
    cx.run_until_parked();
    assert_eq!(line_here(cx), r#""<<<<<<< HEAD""#);
    cx.simulate_keystrokes("c t");
    cx.run_until_parked();
    assert_eq!(
        message(&ws, cx),
        "No conflict is left: :w writes the file, and asks to mark it resolved"
    );
    // vim's other c keys are as they were.
    cx.simulate_keystrokes("g g c w");
    cx.simulate_input("Z");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(
        text(&ws, cx),
        "Z theirs\na2\na3\na4\n5 theirs\na6\na7\na8\n9 ours\na10\n說明 ours\n"
    );
    // So are its other ] keys: ]h goes to the next change from HEAD
    // (read now, not when the gutter gets to it).
    cx.simulate_keystrokes("g g");
    eval_here(&ws, "(buffer-hunks)", cx);
    cx.simulate_keystrokes("] h");
    assert_eq!(cursor(&ws, cx), (5, 1));
    // The sides show no conflict now.
    let theirs_pane = eval_here(&ws, "(with-pane 2 (fn () (buffer-text)))", cx);
    assert!(theirs_pane.contains("5 theirs"), "{theirs_pane}");

    // Written, it asks; y marks it resolved, the sides go and the tab of
    // the repository is back, with the keys.
    cx.simulate_keystrokes(":");
    cx.simulate_input("w");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(shown_panel("git-confirm", cx));
    assert_eq!(
        lisp("(get git-asking :text)", cx),
        "\"No conflict is left in a.txt: mark it resolved (git add), and close the merge?\""
    );
    cx.simulate_keystrokes("y");
    let repo = med_git::Repo::discover(&project.0).unwrap();
    assert!(wait_for(cx, |_| {
        let status = repo.status().unwrap();
        status.len() == 1 && !status[0].is_conflicted() && status[0].has_staged()
    }));
    assert!(wait_for(cx, |cx| !has_line(&ws, "Conflicts (1)", cx)));
    // The file goes too, written: the tab is back with its pane.
    assert_eq!(lisp("git-merge", cx), "nil");
    assert_eq!(
        eval_here(&ws, "(scratch-name)", cx),
        format!("\"git: {root}\"")
    );
    assert!(
        wait_for(cx, |cx| panes(cx)
            == format!(r#"("git: {root}" "git side: {root}")"#)),
        "{}",
        panes(cx)
    );
    assert_eq!(
        project.read("a.txt"),
        "Z theirs\na2\na3\na4\n5 theirs\na6\na7\na8\n9 ours\na10\n說明 ours\n"
    );
}

/// The merge is put away however it ends: a side closed with :q, or the
/// file settled some other way, as from a terminal.
#[gpui::test]
fn a_merge_is_put_away_however_it_ends(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n")]);
    project.git_init();
    project.git(&["add", "-A"]);
    project.git(&["commit", "-q", "-m", "base"]);
    project.git(&["checkout", "-q", "-b", "feature"]);
    fs::write(project.path("a.txt"), "theirs\n").unwrap();
    project.git(&["commit", "-q", "-am", "theirs"]);
    project.git(&["checkout", "-q", "main"]);
    fs::write(project.path("a.txt"), "ours\n").unwrap();
    project.git(&["commit", "-q", "-am", "ours"]);
    let merged = Command::new("git")
        .arg("-C")
        .arg(&project.0)
        .args(["merge", "-q", "feature"])
        .output()
        .unwrap();
    assert!(!merged.status.success());

    let root = project.0.display().to_string();
    let (ws, cx) = open_with(
        &[GIT, NO_SIDE, "(set! git-merge-delay 0)"],
        &project,
        &["b.txt"],
        cx,
    );
    let panes = |cx: &mut VisualTestContext| {
        eval_here(
            &ws,
            "(map (fn (p) (or (get p :scratch) (path-name (or (get p :path) \"-\")))) (panes))",
            cx,
        )
    };
    let open_merge = |cx: &mut VisualTestContext| {
        git_goto(&ws, None, "UU a.txt", cx);
        cx.simulate_keystrokes("enter");
        assert!(wait_for(cx, |cx| active_file(&ws, cx) == Some(project.path("a.txt"))));
        cx.run_until_parked();
        assert_eq!(panes(cx), r#"("ours: a.txt" "a.txt" "theirs: a.txt")"#);
    };

    cx.simulate_keystrokes("space g");
    assert!(wait_for(cx, |cx| has_line(&ws, "Conflicts (1)", cx)));
    open_merge(cx);

    // :q on theirs: ours goes too, and the file keeps none of the keys.
    eval_here(&ws, "(run \"workspace.pane_right\")", cx);
    cx.run_until_parked();
    assert_eq!(eval_here(&ws, "(scratch-name)", cx), "\"theirs: a.txt\"");
    cx.simulate_keystrokes(":");
    cx.simulate_input("q");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(lisp("git-merge", cx), "nil");
    assert_eq!(panes(cx), format!(r#"("git: {root}" "a.txt")"#));
    assert_eq!(
        eval_here(&ws, "(with-pane 1 (fn () (buffer-keys)))", cx),
        "nil"
    );

    // Again; settled in a terminal, git read again puts it away.
    eval_here(&ws, "(run \"workspace.pane_left\")", cx);
    cx.run_until_parked();
    open_merge(cx);
    project.git(&["checkout", "--theirs", "--", "a.txt"]);
    project.git(&["add", "a.txt"]);
    eval_here(&ws, &format!("(git-refresh {root:?})"), cx);
    assert!(wait_for(cx, |cx| lisp("git-merge", cx) == "nil"));
    cx.run_until_parked();
    assert!(!panes(cx).contains("ours:"), "{}", panes(cx));
    assert!(!panes(cx).contains("theirs:"), "{}", panes(cx));
}

#[gpui::test]
fn lists_changes_as_a_tree_with_boxes(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("src/git/a.rs", "a\n"),
        ("src/git/b.rs", "b\n"),
        ("src/main.rs", "main\n"),
        ("lib/deep/z.rs", "z\n"),
        ("top.txt", "top\n"),
    ]);
    project.git_init();
    project.git(&["add", "-A"]);
    project.git(&["commit", "-q", "-m", "first"]);
    for (path, text) in [
        ("src/git/a.rs", "a\nA\n"),
        ("src/git/b.rs", "b\nB\n"),
        ("src/main.rs", "main\nMAIN\n"),
        ("lib/deep/z.rs", "z\nZ\n"),
        ("docs/x.md", "x\n"),
    ] {
        fs::create_dir_all(project.path(path).parent().unwrap()).unwrap();
        fs::write(project.path(path), text).unwrap();
    }
    // Staged, then put back on disk as it was: nothing to show of it.
    fs::write(project.path("top.txt"), "top\nTOP\n").unwrap();
    project.git(&["add", "top.txt"]);
    fs::write(project.path("top.txt"), "top\n").unwrap();

    let (ws, cx) = open_with(&[GIT, NO_SIDE, UNIFIED], &project, &["top.txt"], cx);
    let busy = format!("(git-of \"{}\" :busy)", project.0.display());
    let settled = |cx: &mut VisualTestContext| lisp(&busy, cx) == "nil";
    let changes = |cx: &mut VisualTestContext| -> String {
        let left = left_sides(&text(&ws, cx));
        left.lines()
            .skip_while(|line| !line.starts_with("Changes"))
            .take_while(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    };

    cx.simulate_keystrokes("space g");
    assert!(wait_for(cx, |cx| has_line(&ws, "Changes (6)", cx)));
    assert_eq!(
        changes(cx),
        "Changes (6)\n\
         [ ] ▾ docs/\n  [ ] ? x.md\n\
         [ ] ▾ lib/deep/\n  [ ] M z.rs\n\
         [ ] ▾ src/\n  [ ] ▾ git/\n    [ ] M a.rs\n    [ ] M b.rs\n  [ ] M main.rs\n\
         [-] M top.txt"
    );

    // - on a folder stages every file in it; on one in it that is all
    // staged, unstages that one's, and the folder's box is half checked.
    git_goto(&ws, None, "[ ] ▾ src/", cx);
    cx.simulate_keystrokes("-");
    assert!(wait_for(cx, |cx| has_line(&ws, "[x] ▾ src/", cx)));
    assert!(has_line(&ws, "  [x] ▾ git/", cx) && has_line(&ws, "  [x] M main.rs", cx));
    assert!(wait_for(cx, settled));
    git_goto(&ws, None, "  [x] ▾ git/", cx);
    cx.simulate_keystrokes("-");
    assert!(wait_for(cx, |cx| has_line(&ws, "[-] ▾ src/", cx)));
    assert!(has_line(&ws, "    [ ] M a.rs", cx) && has_line(&ws, "  [x] M main.rs", cx));
    assert!(wait_for(cx, settled));
    assert_eq!(
        cursor(&ws, cx).0,
        line_of(&ws, None, "  [ ] ▾ git/", cx).unwrap()
    );

    // tab closes a folder, and opens it again.
    git_goto(&ws, None, "[-] ▾ src/", cx);
    cx.simulate_keystrokes("tab");
    assert!(wait_for(cx, |cx| has_line(&ws, "[-] ▸ src/", cx)));
    assert!(!has_line(&ws, "  [x] M main.rs", cx));
    cx.simulate_keystrokes("tab");
    assert!(wait_for(cx, |cx| has_line(&ws, "  [x] M main.rs", cx)));

    // Of a change staged and then undone, its diff says why there is
    // none to show; u takes it out of what is staged.
    git_goto(&ws, None, "[-] M top.txt", cx);
    cx.simulate_keystrokes("tab");
    assert!(wait_for(cx, |cx| has_line(
        &ws,
        "  (staged, then put back as it was: u unstages it)",
        cx
    )));
    cx.simulate_keystrokes("u");
    assert!(wait_for(cx, |cx| has_line(&ws, "Changes (5)", cx)));
    assert!(wait_for(cx, settled));

    // On the heading, - stages everything; then, all of it staged,
    // unstages everything.
    git_goto(&ws, None, "Changes (5)", cx);
    cx.simulate_keystrokes("-");
    assert!(wait_for(cx, |cx| has_line(&ws, "[x] ▾ docs/", cx)
        && has_line(&ws, "[x] ▾ src/", cx)));
    assert!(wait_for(cx, settled));
    git_goto(&ws, None, "Changes (5)", cx);
    cx.simulate_keystrokes("-");
    assert!(wait_for(cx, |cx| has_line(&ws, "[ ] ▾ src/", cx)
        && has_line(&ws, "[ ] ▾ lib/deep/", cx)));
    assert!(wait_for(cx, settled));

    // x on a folder asks, and throws away every change in it.
    git_goto(&ws, None, "[ ] ▾ lib/deep/", cx);
    cx.simulate_keystrokes("x");
    cx.run_until_parked();
    assert_eq!(
        lisp("(get git-asking :text)", cx),
        "\"Discard every change to lib/deep/z.rs, staged or not? This cannot be undone.\""
    );
    cx.simulate_keystrokes("y");
    assert!(wait_for(cx, |_| project.read("lib/deep/z.rs") == "z\n"));
    assert!(wait_for(cx, |cx| has_line(&ws, "Changes (4)", cx)));
    assert!(wait_for(cx, settled));
}

#[gpui::test]
fn stages_lines_and_shows_commits_from_the_git_tab(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\ntwo\nthree\n")]);
    project.git_init();
    project.git(&["add", "-A"]);
    project.git(&["commit", "-q", "-m", "first"]);
    fs::write(project.path("a.txt"), "one\nTWO\nthree\nfour\n").unwrap();
    let repo = med_git::Repo::discover(&project.0).unwrap();
    let staged = || {
        let out = Command::new("git")
            .arg("-C")
            .arg(&project.0)
            .args(["show", ":a.txt"])
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap()
    };
    let code = || repo.status().unwrap().first().map(|file| file.code());

    let (ws, cx) = open_with(&[GIT, NO_SIDE, UNIFIED], &project, &["a.txt"], cx);
    let busy = format!("(git-of \"{}\" :busy)", project.0.display());
    let settled = |cx: &mut VisualTestContext| lisp(&busy, cx) == "nil";

    cx.simulate_keystrokes("space g");
    assert!(wait_for(cx, |cx| has_line(&ws, "Changes (1)", cx)));
    cx.simulate_keystrokes("z a");
    assert!(wait_for(cx, |cx| has_line(&ws, "  +four", cx)));
    assert!(has_line(&ws, "  [ ] @@ -1,3 +1,4 @@", cx));

    // V selects lines of the diff, and s stages those and no others. The
    // diff is still of every change from HEAD, the hunk's box half
    // checked, and so is the file's.
    git_goto(&ws, None, "  +four", cx);
    cx.simulate_keystrokes("shift-v s");
    assert!(wait_for(cx, |_| staged() == "one\ntwo\nthree\nfour\n"));
    assert_eq!(code().as_deref(), Some("MM"));
    assert!(wait_for(cx, |cx| has_line(&ws, "[-] M a.txt", cx)));
    assert!(wait_for(cx, settled));
    assert_eq!(mode(&ws, cx), Mode::Normal);
    assert!(wait_for(cx, |cx| has_line(
        &ws,
        "  [-] @@ -1,3 +1,4 @@",
        cx
    )));
    assert!(has_line(&ws, "  +four", cx) && has_line(&ws, "  +TWO", cx));

    // u on the lines selected unstages them: they are staged, and the
    // lines of the diff of what is staged are found for them.
    git_goto(&ws, None, "  +four", cx);
    cx.simulate_keystrokes("shift-v u");
    assert!(wait_for(cx, |_| staged() == "one\ntwo\nthree\n"));
    assert!(wait_for(cx, |cx| has_line(&ws, "[ ] M a.txt", cx)));
    assert!(wait_for(cx, settled));

    // s on a line of a diff, with nothing selected, is its whole hunk;
    // - unchecks the hunk, and checks it again.
    git_goto(&ws, None, "  -two", cx);
    cx.simulate_keystrokes("s");
    assert!(wait_for(cx, |_| staged() == "one\nTWO\nthree\nfour\n"));
    assert!(wait_for(cx, |cx| has_line(&ws, "[x] M a.txt", cx)));
    assert!(wait_for(cx, settled));
    assert!(wait_for(cx, |cx| has_line(
        &ws,
        "  [x] @@ -1,3 +1,4 @@",
        cx
    )));
    git_goto(&ws, None, "  [x] @@ -1,3 +1,4 @@", cx);
    cx.simulate_keystrokes("-");
    assert!(wait_for(cx, |_| staged() == "one\ntwo\nthree\n"));
    assert!(wait_for(cx, settled));
    git_goto(&ws, None, "  -two", cx);
    cx.simulate_keystrokes("-");
    assert!(wait_for(cx, |_| staged() == "one\nTWO\nthree\nfour\n"));
    assert!(wait_for(cx, settled));
    cx.simulate_keystrokes("shift-u");
    assert!(wait_for(cx, |cx| has_line(&ws, "[ ] M a.txt", cx)));
    assert!(wait_for(cx, settled));

    // x asks, and discards only the lines selected.
    assert!(wait_for(cx, |cx| has_line(&ws, "  +four", cx)));
    git_goto(&ws, None, "  +four", cx);
    cx.simulate_keystrokes("shift-v x");
    cx.run_until_parked();
    assert!(shown_panel("git-confirm", cx));
    assert_eq!(
        lisp("(get git-asking :text)", cx),
        "\"Discard what is not staged of the lines selected of a.txt? This cannot be undone.\""
    );
    cx.simulate_keystrokes("y");
    assert!(wait_for(cx, |_| project.read("a.txt") == "one\nTWO\nthree\n"));
    assert!(wait_for(cx, settled));

    // Of a hunk partly staged, x throws away only what is not.
    fs::write(project.path("a.txt"), "one\nTWO\nthree\nfour\n").unwrap();
    eval_here(&ws, "(run \"workspace.sync\")", cx);
    assert!(wait_for(cx, |cx| has_line(&ws, "  +four", cx)));
    assert!(wait_for(cx, settled));
    git_goto(&ws, None, "  +four", cx);
    cx.simulate_keystrokes("shift-v s");
    assert!(wait_for(cx, |_| staged() == "one\ntwo\nthree\nfour\n"));
    assert!(wait_for(cx, settled));
    assert!(wait_for(cx, |cx| has_line(
        &ws,
        "  [-] @@ -1,3 +1,4 @@",
        cx
    )));
    git_goto(&ws, None, "  +four", cx);
    cx.simulate_keystrokes("x");
    cx.run_until_parked();
    assert_eq!(
        lisp("(get git-asking :text)", cx),
        "\"Discard what is not staged of this hunk of a.txt? This cannot be undone.\""
    );
    cx.simulate_keystrokes("y");
    assert!(wait_for(cx, |_| project.read("a.txt") == "one\ntwo\nthree\nfour\n"));
    assert!(wait_for(cx, settled));
    assert!(wait_for(cx, |cx| has_line(&ws, "[x] M a.txt", cx)));
    // What is staged of it, u takes back; then TWO is put in again.
    git_goto(&ws, None, "[x] M a.txt", cx);
    cx.simulate_keystrokes("u");
    assert!(wait_for(cx, |_| staged() == "one\ntwo\nthree\n"));
    assert!(wait_for(cx, settled));
    fs::write(project.path("a.txt"), "one\nTWO\nthree\n").unwrap();
    eval_here(&ws, "(run \"workspace.sync\")", cx);
    assert!(wait_for(cx, |cx| has_line(&ws, "  +TWO", cx)));
    assert!(wait_for(cx, settled));

    // enter on a line of the diff opens the file there.
    assert!(wait_for(cx, |cx| has_line(&ws, "  +TWO", cx)
        && !has_line(&ws, "  +four", cx)));
    git_goto(&ws, None, "  +TWO", cx);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));
    assert_eq!(cursor(&ws, cx).0, 2);

    // enter on a commit shows its changes in a tab of text, where enter
    // opens the file at the line, and q closes the tab.
    cx.simulate_keystrokes("space g");
    assert!(wait_for(cx, |cx| has_line(&ws, "Commits (1)", cx)));
    cx.simulate_keystrokes("shift-g enter");
    assert!(wait_for(cx, |cx| has_line(&ws, "+three", cx)));
    let titles = tab_titles(&ws, cx);
    assert!(titles[2].starts_with("commit ") && titles[2].ends_with(" first"));
    git_goto(&ws, None, "+three", cx);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));
    assert_eq!(cursor(&ws, cx).0, 3);
    cx.simulate_keystrokes("space g");
    assert!(wait_for(cx, |cx| has_line(&ws, "Commits (1)", cx)));
    cx.simulate_keystrokes("shift-g enter");
    assert!(wait_for(cx, |cx| has_line(&ws, "+three", cx)));
    cx.simulate_keystrokes("q");
    cx.run_until_parked();
    assert_eq!(tab_titles(&ws, cx).len(), 2);
}

#[gpui::test]
fn rebases_and_merges_from_the_git_tab(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n")]);
    project.git_init();
    for name in ["a", "b", "c"] {
        fs::write(project.path(&format!("{name}.txt")), name).unwrap();
        project.git(&["add", "-A"]);
        project.git(&["commit", "-q", "-m", name]);
    }
    let repo = med_git::Repo::discover(&project.0).unwrap();
    let subjects = || -> Vec<String> {
        let log = repo.log(None, 10).unwrap();
        log.into_iter().map(|commit| commit.subject).collect()
    };
    // The line of the commit with that subject, up to what is at its
    // right: its graph, its hash, its names and its subject.
    let commit_line = |subject: &str, ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        let text = text(ws, cx);
        let line = text.lines().find_map(|line| {
            let words = line.trim_start_matches(|c| "●│─╮╯╭╰├┤┼ ".contains(c));
            let left = left_sides(words);
            let graph = line.len() - words.len();
            left.ends_with(&format!(" {subject}"))
                .then(|| line[..graph + left.len()].to_string())
        });
        line.unwrap_or_else(|| panic!("no commit {subject} in\n{text}"))
    };

    let (ws, cx) = open_with(&[GIT, NO_SIDE, UNIFIED], &project, &["a.txt"], cx);
    let busy = format!("(git-of \"{}\" :busy)", project.0.display());
    let settled = |cx: &mut VisualTestContext| lisp(&busy, cx) == "nil";

    cx.simulate_keystrokes("space g");
    assert!(wait_for(cx, |cx| has_line(&ws, "Commits (3)", cx)));

    // ri lists the commits from the line's on as text, the first done
    // first; a line taken away is a commit left out, and :w does it.
    let line = commit_line("b", &ws, cx);
    git_goto(&ws, None, &line, cx);
    cx.simulate_keystrokes("r i");
    cx.run_until_parked();
    let todo = text(&ws, cx);
    let picks: Vec<&str> = todo.lines().take(3).collect();
    assert!(
        picks[0].starts_with("pick ") && picks[0].ends_with(" b"),
        "{todo}"
    );
    assert!(
        picks[1].starts_with("pick ") && picks[1].ends_with(" c"),
        "{todo}"
    );
    assert!(picks[2].starts_with("# The commits to do again"), "{todo}");
    cx.simulate_keystrokes("d d : w enter");
    assert!(wait_for(cx, |_| subjects() == ["c", "a"]));
    assert!(wait_for(cx, |cx| has_line(&ws, "Commits (2)", cx)));
    assert!(wait_for(cx, settled));
    assert!(!project.path("b.txt").exists());

    // Two branches change the same line.
    project.git(&["checkout", "-q", "-b", "feature"]);
    fs::write(project.path("a.txt"), "theirs\n").unwrap();
    project.git(&["commit", "-q", "-am", "theirs"]);
    project.git(&["checkout", "-q", "main"]);
    fs::write(project.path("a.txt"), "ours\n").unwrap();
    project.git(&["commit", "-q", "-am", "ours"]);
    cx.simulate_keystrokes("g r");
    assert!(wait_for(cx, |cx| has_line(&ws, "  feature", cx)));
    // ri is for the commits of the branch the repository is on, though the
    // log lists feature's too.
    let line = commit_line("theirs", &ws, cx);
    git_goto(&ws, None, &line, cx);
    cx.simulate_keystrokes("r i");
    cx.run_until_parked();
    assert_eq!(
        message(&ws, cx),
        "ri is for a commit of main, the branch the repository is on"
    );

    // a on a branch merges it, after asking. Git stops for the conflict,
    // and the tab says so.
    git_goto(&ws, None, "  feature", cx);
    cx.simulate_keystrokes("a");
    cx.run_until_parked();
    assert_eq!(
        lisp("(get git-asking :text)", cx),
        "\"Merge feature into main?\""
    );
    cx.simulate_keystrokes("y");
    assert!(wait_for(cx, |cx| has_line(&ws, "Merge in progress", cx)));
    assert!(wait_for(cx, settled));
    assert!(has_line(&ws, "Conflicts (1)", cx));
    assert!(has_line(&ws, "UU a.txt", cx));
    // rc will not go on while there are conflicts.
    cx.simulate_keystrokes("r c");
    cx.run_until_parked();
    assert!(message(&ws, cx).starts_with("There are conflicts still"));
    // T settles the file as their side has it, and rc goes on.
    git_goto(&ws, None, "UU a.txt", cx);
    cx.simulate_keystrokes("shift-t");
    assert!(wait_for(cx, |cx| !has_line(&ws, "Conflicts (1)", cx)));
    assert!(wait_for(cx, settled));
    assert_eq!(project.read("a.txt"), "theirs\n");
    cx.simulate_keystrokes("r c");
    assert!(wait_for(cx, |_| repo.progress().is_none()));
    assert!(wait_for(cx, |cx| !has_line(&ws, "Merge in progress", cx)));
    assert!(wait_for(cx, settled));
    assert!(subjects()[0].starts_with("Merge"));

    // rh resets to the commit on the line, after asking.
    let line = commit_line("ours", &ws, cx);
    git_goto(&ws, None, &line, cx);
    cx.simulate_keystrokes("r h");
    cx.run_until_parked();
    assert!(shown_panel("git-confirm", cx));
    cx.simulate_keystrokes("y");
    assert!(wait_for(cx, |_| subjects()[0] == "ours"));
    assert!(wait_for(cx, settled));
    assert_eq!(project.read("a.txt"), "ours\n");

    // ro rebases onto the branch on the line, after asking. The two
    // conflict: git stops, the tab says how far it is, and ra gives the
    // rebase up, after asking again.
    cx.simulate_keystrokes("g r");
    assert!(wait_for(cx, settled));
    git_goto(&ws, None, "  feature", cx);
    cx.simulate_keystrokes("r o y");
    assert!(wait_for(cx, |cx| has_line(
        &ws,
        "Rebase in progress, stopped at 1 of 1",
        cx
    )));
    assert!(wait_for(cx, settled));
    cx.simulate_keystrokes("r a");
    cx.run_until_parked();
    assert_eq!(
        lisp("(get git-asking :text)", cx),
        "\"Give up the rebase? All is as before it.\""
    );
    cx.simulate_keystrokes("y");
    assert!(wait_for(cx, |_| repo.progress().is_none()));
    assert!(wait_for(cx, |cx| !has_line(
        &ws,
        "Rebase in progress, stopped at 1 of 1",
        cx
    )));
    assert_eq!(subjects()[0], "ours");
}

#[gpui::test]
fn follows_remotes_and_names_tags_from_the_git_tab(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n")]);
    project.git_init();
    project.git(&["add", "-A"]);
    project.git(&["commit", "-q", "-m", "first"]);
    // A remote with a branch that is not here, and a tag.
    let remote = project.0.with_extension("remote");
    let made = Command::new("git")
        .args(["init", "-q", "--bare", "-b", "main"])
        .arg(&remote)
        .status()
        .unwrap();
    assert!(made.success());
    project.git(&["remote", "add", "origin", remote.to_str().unwrap()]);
    project.git(&["push", "-q", "-u", "origin", "main"]);
    project.git(&["checkout", "-q", "-b", "feature"]);
    fs::write(project.path("b.txt"), "b\n").unwrap();
    project.git(&["add", "-A"]);
    project.git(&["commit", "-q", "-m", "add b"]);
    project.git(&["push", "-q", "-u", "origin", "feature"]);
    project.git(&["checkout", "-q", "main"]);
    project.git(&["branch", "-q", "-D", "feature"]);
    project.git(&["tag", "v1"]);
    let repo = med_git::Repo::discover(&project.0).unwrap();
    // What the remote itself has.
    let there = |args: &[&str]| {
        let out = Command::new("git")
            .arg("-C")
            .arg(&remote)
            .args(args)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };

    let (ws, cx) = open_with(&[GIT, NO_SIDE, UNIFIED], &project, &["a.txt"], cx);
    let busy = format!("(git-of \"{}\" :busy)", project.0.display());
    let settled = |cx: &mut VisualTestContext| lisp(&busy, cx) == "nil";
    let asked = |cx: &mut VisualTestContext| lisp("(get git-asking :text)", cx);

    // The branches of the remote and the tags have their headings, with
    // nothing under them until tab opens one.
    cx.simulate_keystrokes("space g");
    assert!(wait_for(cx, |cx| has_line(&ws, "Tags (1)", cx)));
    assert!(has_line(&ws, "Remotes (2)", cx));
    assert!(!has_line(&ws, "  origin/feature", cx));
    assert!(!has_line(&ws, "  v1 first", cx));
    git_goto(&ws, None, "Remotes (2)", cx);
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    assert!(has_line(&ws, "  origin/feature", cx));
    assert!(has_line(&ws, "  origin/main", cx));

    // enter on a branch of the remote makes the branch here that follows
    // it, and goes to it.
    git_goto(&ws, None, "  origin/feature", cx);
    cx.simulate_keystrokes("enter");
    assert!(wait_for(cx, |cx| has_line(&ws, "* feature", cx)));
    assert!(wait_for(cx, settled));
    let head = repo.head().unwrap();
    assert_eq!(head.name, "feature");
    assert_eq!(head.upstream.as_deref(), Some("origin/feature"));
    assert!(project.path("b.txt").exists());
    // a merges it, after asking, as it does a branch here.
    git_goto(&ws, None, "  origin/main", cx);
    cx.simulate_keystrokes("a");
    cx.run_until_parked();
    assert_eq!(asked(cx), "\"Merge origin/main into feature?\"");
    cx.simulate_keystrokes("n");
    cx.run_until_parked();

    // ct names what is on the line: a name, and after a space the
    // message of a tag that has one of its own.
    git_goto(&ws, None, "  main", cx);
    cx.simulate_keystrokes("c t");
    cx.run_until_parked();
    assert!(shown_panel("git-prompt", cx));
    assert_eq!(
        lisp("(get git-naming :label)", cx),
        "\"New tag at main: a name, then a message if it has one\""
    );
    cx.simulate_input("v2 the second");
    cx.simulate_keystrokes("enter");
    assert!(wait_for(cx, |cx| has_line(&ws, "Tags (2)", cx)));
    assert!(wait_for(cx, settled));
    let tags = repo.tags().unwrap();
    let made = tags.iter().find(|tag| tag.name == "v2").unwrap();
    assert!(made.annotated);
    assert_eq!(made.subject, "the second");
    assert_eq!(
        repo.log(Some("refs/tags/v2"), 1).unwrap()[0].subject,
        "first"
    );

    // P on a tag sends that tag, and nothing else, to the remote.
    git_goto(&ws, None, "Tags (2)", cx);
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    assert!(has_line(&ws, "  v1 first", cx));
    git_goto(&ws, None, "  v2 the second", cx);
    cx.simulate_keystrokes("shift-p");
    assert!(wait_for(cx, |_| there(&["tag", "--list"]) == "v2"));
    assert!(wait_for(cx, settled));
    // enter shows it in a tab of its own, which q closes.
    git_goto(&ws, None, "  v2 the second", cx);
    cx.simulate_keystrokes("enter");
    assert!(wait_for(cx, |cx| tab_titles(&ws, cx)
        .last()
        .is_some_and(|title| title == "tag v2")));
    assert!(text(&ws, cx).contains("the second"));
    cx.simulate_keystrokes("q");
    cx.run_until_parked();
    assert!(has_line(&ws, "Tags (2)", cx));

    // x deletes the tag here, after asking.
    git_goto(&ws, None, "  v1 first", cx);
    cx.simulate_keystrokes("x");
    cx.run_until_parked();
    assert_eq!(
        asked(cx),
        "\"Delete the tag v1? A remote that has it keeps it.\""
    );
    cx.simulate_keystrokes("y");
    assert!(wait_for(cx, |cx| has_line(&ws, "Tags (1)", cx)));
    assert!(wait_for(cx, settled));
    assert_eq!(repo.tags().unwrap().len(), 1);

    // And on a branch of the remote, it is the remote's that goes.
    git_goto(&ws, None, "  origin/feature", cx);
    cx.simulate_keystrokes("x");
    cx.run_until_parked();
    assert_eq!(
        asked(cx),
        "\"Delete feature on origin itself? It is gone for everyone who uses the remote.\""
    );
    assert_eq!(there(&["branch", "--list", "feature"]), "feature");
    cx.simulate_keystrokes("y");
    assert!(wait_for(cx, |cx| has_line(&ws, "Remotes (1)", cx)));
    assert!(wait_for(cx, settled));
    assert_eq!(there(&["branch", "--list", "feature"]), "");
    assert!(!has_line(&ws, "  origin/feature", cx));
    let _ = fs::remove_dir_all(&remote);
}

#[gpui::test]
fn blames_a_file_in_a_tab(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\ntwo\nthree\n")]);
    project.git_init();
    project.git(&["add", "-A"]);
    project.git(&["commit", "-q", "-m", "first"]);
    fs::write(project.path("a.txt"), "one\nTWO\nthree\n").unwrap();
    project.git(&["commit", "-q", "-am", "shout"]);
    // And a line no commit has yet.
    fs::write(project.path("a.txt"), "one\nTWO\nthree\nfour\n").unwrap();
    let repo = med_git::Repo::discover(&project.0).unwrap();
    let log = repo.log(None, 10).unwrap();
    let (second, first) = (&log[0].hash[..8], &log[1].hash[..8]);
    let day = repo.blame("a.txt", None).unwrap()[0].date.clone();
    let here =
        |ws: &Entity<Workspace>, cx: &mut VisualTestContext| eval_here(ws, "(scratch-name)", cx);

    let (ws, cx) = open_with(&[GIT, NO_SIDE, UNIFIED], &project, &["a.txt"], cx);
    // space b in a file: each of its lines with its commit and the day
    // before it, the cursor on the line it was on.
    cx.simulate_keystrokes("j space b");
    assert!(wait_for(cx, |cx| tab_titles(&ws, cx) == ["a.txt", "blame a.txt"]));
    assert_eq!(
        text(&ws, cx),
        format!(
            "{first} {day} │ one\n{second} {day} │ TWO\n{first} {day} │ three\n        uncommitted │ four\n"
        )
    );
    assert_eq!(cursor(&ws, cx), (2, 1));
    assert_eq!(mode(&ws, cx), Mode::Normal);

    // enter shows the commit of the line; a line with none says so.
    cx.simulate_keystrokes("shift-g enter");
    cx.run_until_parked();
    assert_eq!(message(&ws, cx), "No commit has this line yet");
    cx.simulate_keystrokes("g g j enter");
    let title = format!("commit {second} shout");
    assert!(wait_for(cx, |cx| tab_titles(&ws, cx)
        .last()
        .is_some_and(|last| *last == title)));
    assert!(text(&ws, cx).contains("\n+TWO\n"));
    cx.simulate_keystrokes("q");
    cx.run_until_parked();
    assert_eq!(here(&ws, cx), "\"blame a.txt\"");

    // ~ blames the file as it was before the line's commit: what the
    // line took the place of. Lines of one commit that follow each other
    // name it once.
    assert_eq!(cursor(&ws, cx).0, 2);
    cx.simulate_keystrokes("~");
    let before = format!("blame a.txt @ {first}");
    assert!(wait_for(cx, |cx| tab_titles(&ws, cx)
        .last()
        .is_some_and(|last| *last == before)));
    let blank = " ".repeat(19);
    assert_eq!(
        text(&ws, cx),
        format!("{first} {day} │ one\n{blank} │ two\n{blank} │ three\n")
    );
    assert_eq!(cursor(&ws, cx), (2, 1));
    // Before the first commit, there was no file.
    cx.simulate_keystrokes("~");
    cx.run_until_parked();
    assert_eq!(
        message(&ws, cx),
        "The file was not there before this commit"
    );

    // o opens the file at the line.
    cx.simulate_keystrokes("j o");
    cx.run_until_parked();
    assert_eq!(here(&ws, cx), "nil");
    assert_eq!(cursor(&ws, cx).0, 3);

    // In the tab of the repository, space b is for the file on the line.
    cx.simulate_keystrokes("space g");
    assert!(wait_for(cx, |cx| has_line(&ws, "Changes (1)", cx)));
    git_goto(&ws, None, "[ ] M a.txt", cx);
    cx.simulate_keystrokes("space b");
    assert!(wait_for(cx, |cx| here(&ws, cx) == "\"blame a.txt\""));
    assert_eq!(cursor(&ws, cx), (1, 1));
    // And q closes the tab.
    cx.simulate_keystrokes("q");
    cx.run_until_parked();
    assert!(!tab_titles(&ws, cx).contains(&"blame a.txt".to_string()));
}

#[gpui::test]
fn stashes_and_amends_from_the_git_tab(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n")]);
    project.git_init();
    project.git(&["add", "-A"]);
    project.git(&["commit", "-q", "-m", "first"]);
    project.git(&["checkout", "-q", "-b", "feature"]);
    fs::write(project.path("b.txt"), "b\n").unwrap();
    project.git(&["add", "-A"]);
    project.git(&["commit", "-q", "-m", "add b"]);
    project.git(&["checkout", "-q", "main"]);
    fs::write(project.path("a.txt"), "one\ntwo\n").unwrap();
    let repo = med_git::Repo::discover(&project.0).unwrap();

    let (ws, cx) = open_with(&[GIT, NO_SIDE, UNIFIED], &project, &["a.txt"], cx);
    let busy = format!("(git-of \"{}\" :busy)", project.0.display());
    let settled = |cx: &mut VisualTestContext| lisp(&busy, cx) == "nil";
    cx.simulate_keystrokes("space g");
    assert!(wait_for(cx, |cx| has_line(&ws, "Changes (1)", cx)));

    // cs stashes every change; enter on the stash shows it as text.
    cx.simulate_keystrokes("c s");
    assert!(wait_for(cx, |cx| has_line(&ws, "Stashes (1)", cx)));
    assert!(wait_for(cx, settled));
    assert!(has_line(&ws, "Nothing changed", cx));
    assert_eq!(project.read("a.txt"), "one\n");
    let stash = "stash@{0} WIP on main";
    let stash_line = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        let text = text(ws, cx);
        text.lines()
            .find(|line| line.starts_with(stash))
            .map(str::to_string)
    };
    // Found again each time: when it was made, at its right, changes.
    git_goto(&ws, None, &stash_line(&ws, cx).unwrap(), cx);
    cx.simulate_keystrokes("enter");
    assert!(wait_for(cx, |cx| has_line(&ws, "+two", cx)));
    cx.simulate_keystrokes("q");
    cx.run_until_parked();
    assert!(has_line(&ws, "Stashes (1)", cx));

    // a applies it and keeps it, x drops it after asking, and A, on
    // another one, applies and drops at once.
    cx.simulate_keystrokes("a");
    assert!(wait_for(cx, |cx| has_line(&ws, "Changes (1)", cx)));
    assert!(wait_for(cx, settled));
    assert_eq!(project.read("a.txt"), "one\ntwo\n");
    git_goto(&ws, None, &stash_line(&ws, cx).unwrap(), cx);
    cx.simulate_keystrokes("x y");
    assert!(wait_for(cx, |cx| !has_line(&ws, "Stashes (1)", cx)));
    assert!(wait_for(cx, settled));
    cx.simulate_keystrokes("c s");
    assert!(wait_for(cx, |cx| stash_line(&ws, cx).is_some()));
    assert!(wait_for(cx, settled));
    git_goto(&ws, None, &stash_line(&ws, cx).unwrap(), cx);
    cx.simulate_keystrokes("shift-a");
    assert!(wait_for(cx, |cx| has_line(&ws, "Changes (1)", cx)));
    assert!(wait_for(cx, settled));
    assert!(repo.stashes().unwrap().is_empty());

    // ce puts what is staged into the last commit, its message kept.
    git_goto(&ws, None, "[ ] M a.txt", cx);
    cx.simulate_keystrokes("s");
    assert!(wait_for(cx, |cx| has_line(&ws, "[x] M a.txt", cx)));
    assert!(wait_for(cx, settled));
    cx.simulate_keystrokes("c e");
    assert!(wait_for(cx, |cx| has_line(&ws, "Nothing changed", cx)));
    assert!(wait_for(cx, settled));
    let log = repo.log(None, 10).unwrap();
    assert_eq!((log.len(), log[0].subject.as_str()), (1, "first"));

    // ca opens the pane to amend the last commit, with its message to
    // change, and :w amends.
    let amend = "# [x] amend: :w puts what is staged into the last commit, with this message\n";
    let anew = "# [ ] amend: :w commits what is staged (ca in the tab switches it)\n";
    let end = "\n# Lines that start with # are left out; q in the tab closes this too.\n";
    cx.simulate_keystrokes("c a");
    assert!(wait_for(cx, |cx| text(&ws, cx) == format!("{amend}first\n{end}")));
    assert_eq!(cursor(&ws, cx), (2, 1));
    cx.simulate_keystrokes("shift-a");
    cx.simulate_input(", again");
    cx.simulate_keystrokes("escape : w enter");
    assert!(wait_for(cx, |_| repo.log(None, 10).unwrap()[0].subject
        == "first, again"));
    // The pane is for a commit anew again, and empty.
    assert!(wait_for(cx, |cx| text(&ws, cx) == format!("{anew}{end}")));
    eval_here(&ws, "(run \"workspace.pane_up\")", cx);
    // The log lists every branch's commits: feature's too.
    assert!(
        wait_for(cx, |cx| has_line(&ws, "Commits (3)", cx)),
        "{}",
        text(&ws, cx)
    );
    assert!(wait_for(cx, settled));
    assert_eq!(repo.log(None, 10).unwrap().len(), 1);
    // With the pane up, ca switches it, the keys staying in the tab: the
    // last message is put in where there was none, and a message written
    // stays when it is switched back.
    let pane =
        |cx: &mut VisualTestContext| eval_here(&ws, "(with-pane 1 (fn () (buffer-text)))", cx);
    cx.simulate_keystrokes("c a");
    assert!(wait_for(cx, |cx| pane(cx)
        == format!("{:?}", format!("{amend}first, again\n{end}"))));
    assert!(eval_here(&ws, "(scratch-name)", cx).starts_with("\"git: "));
    cx.simulate_keystrokes("c a");
    assert!(wait_for(cx, |cx| pane(cx)
        == format!("{:?}", format!("{anew}first, again\n{end}"))));
    eval_here(
        &ws,
        "(with-pane 1 (fn () (git-message-fill (project-root) \"\")))",
        cx,
    );

    // A message that git would not take is there the next time: with
    // nothing staged, a commit fails, and the message stays in the pane.
    project.git(&["commit", "-q", "--allow-empty", "-m", "empty"]);
    fs::write(project.path("a.txt"), "one\ntwo\nthree\n").unwrap();
    project.git(&["add", "-A"]);
    cx.simulate_keystrokes("g r");
    assert!(wait_for(cx, |cx| has_line(&ws, "[x] M a.txt", cx)));
    cx.simulate_keystrokes("c c");
    cx.run_until_parked();
    assert!(eval_here(&ws, "(scratch-name)", cx).starts_with("\"git commit: "));
    cx.simulate_keystrokes("g g d G i");
    cx.simulate_input("lost?");
    // Nothing is staged any more by the time it is written.
    project.git(&["reset", "-q"]);
    cx.simulate_keystrokes("escape : w enter");
    assert!(wait_for(cx, |cx| message(&ws, cx).starts_with("commit failed: ")));
    assert_eq!(text(&ws, cx), "lost?\n");
    eval_here(&ws, "(run \"workspace.pane_up\")", cx);
    assert!(wait_for(cx, |cx| has_line(&ws, "[ ] M a.txt", cx)));
    assert!(wait_for(cx, settled));
    assert_eq!(repo.log(None, 10).unwrap()[0].subject, "empty");
    // What git said of it is under the branch, for as long as it matters.
    assert!(
        text(&ws, cx).contains("\ngit commit: "),
        "{}",
        text(&ws, cx)
    );
    // Staged now, cc in the tab commits with what is in the pane.
    git_goto(&ws, None, "[ ] M a.txt", cx);
    cx.simulate_keystrokes("s");
    assert!(wait_for(cx, |cx| has_line(&ws, "[x] M a.txt", cx)));
    assert!(wait_for(cx, settled));
    cx.simulate_keystrokes("c c");
    assert!(wait_for(cx, |_| repo.log(None, 10).unwrap()[0].subject == "lost?"));
    assert!(wait_for(cx, settled));
    assert!(wait_for(cx, |cx| pane(cx) == format!("{:?}", format!("{anew}{end}"))));
    // Closed while it was to amend, it is for a commit anew the next
    // time, with no message.
    cx.simulate_keystrokes("c a");
    assert!(wait_for(cx, |cx| pane(cx)
        == format!("{:?}", format!("{amend}lost?\n{end}"))));
    cx.simulate_keystrokes("q");
    cx.run_until_parked();
    assert_eq!(eval_here(&ws, "(length (panes))", cx), "1");
    cx.simulate_keystrokes("space g");
    assert!(wait_for(cx, |cx| has_line(&ws, "Nothing changed", cx)));
    assert_eq!(
        lisp(&format!("(git-of \"{}\" :amend)", project.0.display()), cx),
        "false"
    );
    assert_eq!(
        lisp(&format!("(git-of \"{}\" :draft)", project.0.display()), cx),
        "nil"
    );

    // a on a commit of another branch makes its changes here.
    cx.simulate_keystrokes("g r");
    assert!(wait_for(cx, |cx| has_line(&ws, "  feature", cx)));
    git_goto(&ws, None, "  feature", cx);
    cx.simulate_keystrokes("enter");
    assert!(wait_for(cx, |cx| has_line(&ws, "* feature", cx)));
    assert!(wait_for(cx, settled));
    let add_b = repo.log(None, 10).unwrap()[0].hash.clone();
    git_goto(&ws, None, "  main", cx);
    cx.simulate_keystrokes("enter");
    assert!(wait_for(cx, |cx| has_line(&ws, "* main", cx)));
    assert!(wait_for(cx, settled));
    assert!(!project.path("b.txt").exists());
    eval_here(
        &ws,
        &format!("(git-do (project-root) \"cherry-pick\" (list 'cherry-pick \"{add_b}\"))"),
        cx,
    );
    assert!(wait_for(cx, |_| project.path("b.txt").exists()));
    assert!(wait_for(cx, settled));
    // rv on its line undoes it with a commit of its own.
    let text_now = left_sides(&text(&ws, cx));
    // Not what git said of the cherry-pick, which is on show too.
    let line = text_now
        .lines()
        .find(|line| line.ends_with(") add b"))
        .unwrap();
    git_goto(&ws, None, line, cx);
    cx.simulate_keystrokes("r v");
    let reverted = wait_for(cx, |_| !project.path("b.txt").exists());
    assert!(reverted, "{}\n{}", message(&ws, cx), text(&ws, cx));
    assert!(wait_for(cx, settled));
    assert!(repo.log(None, 10).unwrap()[0].subject.starts_with("Revert"));
}

#[gpui::test]
fn switches_branches_from_the_title_bar(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n")]);
    project.git_init();
    project.git(&["add", "-A"]);
    project.git(&["commit", "-q", "-m", "first"]);
    project.git(&["branch", "feature"]);
    let repo = med_git::Repo::discover(&project.0).unwrap();

    let (ws, cx) = open_with(&[TITLEBAR], &project, &["a.txt"], cx);
    let branch = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            let vars = ws.bar_vars(cx);
            let (_, value) = vars.iter().find(|(name, _)| *name == "branch").unwrap();
            value.to_string()
        })
    };
    assert!(wait_for(cx, |cx| branch(&ws, cx) == "\"main\""));

    // The branch is at the right of the title bar, and a click on it
    // lists every branch, the current one first.
    let width = cx.update(|window, _| f32::from(window.viewport_size().width));
    cx.simulate_click(point(px(width - 30.), px(TITLE / 2.)), Modifiers::none());
    assert!(wait_for(cx, |cx| shown("titlebar-branches", cx)));
    assert_eq!(
        lisp("(map (fn (b) (get b :name)) titlebar-branches)", cx),
        r#"("main" "feature")"#
    );

    // Choosing another checks it out, and the bar follows.
    eval_in(&ws, "(titlebar-checkout (car (cdr titlebar-branches)))", cx);
    assert!(!shown("titlebar-branches", cx));
    assert!(wait_for(cx, |cx| branch(&ws, cx) == "\"feature\""));
    assert_eq!(repo.head().unwrap().name, "feature");
}

#[gpui::test]
fn the_picker_lists_the_branches_of_the_title_bar(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n")]);
    project.git_init();
    project.git(&["add", "-A"]);
    project.git(&["commit", "-q", "-m", "first"]);
    project.git(&["branch", "feature"]);
    let repo = med_git::Repo::discover(&project.0).unwrap();

    // Each a plugin in its own module, and the picker after the title
    // bar: the command looks for the picker when it is run.
    let config = Project::new(&[(
        "init.mlisp",
        "(use \"med:titlebar\")\n(use \"med:picker\")\n",
    )]);
    let init = config.path("init.mlisp");
    let said = cx.update(|cx| {
        crate::init(cx);
        cx.global_mut::<crate::Settings>().lsp = false;
        cx.global_mut::<crate::Settings>().examples_dir = Some(examples_dir());
        assert!(crate::script::run_init(&init, cx));
        crate::script::take_message(cx)
    });
    assert_eq!(said, None);
    let root = project.0.clone();
    let files = vec![project.path("a.txt")];
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new(root, files, window, cx));
    cx.run_until_parked();
    let run = |ws: &Entity<Workspace>, name: &str, cx: &mut VisualTestContext| {
        ws.update_in(cx, |ws, window, cx| {
            ws.run_command(name, &crate::commands::Args::default(), window, cx)
        });
    };

    // The picker has them, not the title bar's own popup: the one
    // checked out last, after a dot.
    run(&ws, "titlebar.branches", cx);
    assert!(wait_for(cx, |cx| {
        shown("picker", cx) && lisp("(length (picker/picker-items))", cx) == "2"
    }));
    assert!(!shown("titlebar-branches", cx));
    assert_eq!(lisp("(picker/picker-source-name)", cx), "branches");
    assert_eq!(
        lisp(
            "(map (fn (row) (get row :label)) (picker/picker-items))",
            cx
        ),
        r#"("feature" "● main")"#
    );

    // Enter checks out the first, a branch that is not the one there is.
    cx.simulate_keystrokes("enter");
    assert!(wait_for(cx, |_| repo.head().unwrap().name == "feature"));
    assert!(!shown("picker", cx));

    // The picker's own command for them is there from then on.
    run(&ws, "picker.branches", cx);
    assert!(wait_for(cx, |cx| {
        lisp(
            "(map (fn (row) (get row :label)) (picker/picker-items))",
            cx,
        ) == r#"("main" "● feature")"#
    }));
}

#[gpui::test]
fn mouse_and_app_shortcuts(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.rs", "fn main() {\n    let value = 1;\n}\n"),
        ("b.rs", "// b\n"),
    ]);
    let (ws, cx) = open(&project, &["a.rs", "b.rs"], cx);
    let editor = ws.read_with(cx, |ws, _| ws.active_editor().unwrap().clone());

    // Clicking a character puts the cursor on it (hit-testing agrees with
    // where the text was painted).
    let target = editor.read_with(cx, |e, _| e.buf.line_start(1) + 8);
    let cell = editor
        .read_with(cx, |e, _| e.cell_origin(target))
        .expect("editor was painted");
    cx.simulate_click(point(cell.x + px(2.), cell.y + px(4.)), Modifiers::none());
    assert_eq!(cursor(&ws, cx), (2, 9));
    cx.simulate_keystrokes("c i w n a m e escape");
    assert_eq!(text(&ws, cx), "fn main() {\n    let name = 1;\n}\n");

    // ⌘S saves, ⌘W closes, ⌘⇧] switches tabs.
    cx.simulate_keystrokes("cmd-s");
    assert_eq!(project.read("a.rs"), "fn main() {\n    let name = 1;\n}\n");
    cx.simulate_keystrokes("cmd-shift-]");
    assert_eq!(active_file(&ws, cx), Some(project.path("b.rs")));
    cx.simulate_keystrokes("cmd-w");
    assert_eq!(ws.read_with(cx, |ws, _| ws.tabs().len()), 1);
    assert_eq!(active_file(&ws, cx), Some(project.path("a.rs")));

    // ⌘V pastes the system clipboard, in insert mode and in normal mode.
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("// pasted\n".into()));
    cx.simulate_keystrokes("g g cmd-v");
    assert_eq!(
        text(&ws, cx),
        "// pasted\nfn main() {\n    let name = 1;\n}\n"
    );
    cx.simulate_keystrokes("shift-g shift-a cmd-v escape");
    assert_eq!(
        text(&ws, cx),
        "// pasted\nfn main() {\n    let name = 1;\n}// pasted\n\n"
    );
}

#[gpui::test]
fn keys_and_commands_are_data(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one two\n"), ("b.txt", "b\n")]);
    let (ws, cx) = open_with(&[TREE], &project, &["a.txt", "b.txt"], cx);
    let message = |cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, _| ws.message.clone().unwrap_or_default())
    };

    // Nothing about a key is fixed: the tables can change while running.
    cx.update(|_, cx| {
        let keymap = &mut cx.global_mut::<crate::VimGlobal>().0.keymap;
        keymap.bind(MapMode::Normal, "<Space>n", "workspace.next_tab");
        keymap.bind(MapMode::Normal, "Q", "operator.delete");
        assert!(keymap.unbind(MapMode::Normal, "gt"));
        cx.global_mut::<PanelKeymaps>()
            .bind("tree", "x", "tree.close");
    });
    cx.simulate_keystrokes("space n");
    assert_eq!(active_file(&ws, cx), Some(project.path("b.txt")));
    cx.simulate_keystrokes("g t");
    assert_eq!(active_file(&ws, cx), Some(project.path("b.txt")));

    // Every command can be run by name from the command line.
    cx.simulate_keystrokes(":");
    cx.simulate_input("workspace.prev_tab");
    cx.simulate_keystrokes("enter");
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));
    cx.simulate_keystrokes(":");
    cx.simulate_input("nope");
    cx.simulate_keystrokes("enter");
    assert_eq!(message(cx), "Not an editor command: nope");

    // An engine command on a new key, with the grammar still around it.
    cx.simulate_keystrokes("shift-q w");
    assert_eq!(text(&ws, cx), "two\n");

    // `space` starts the leader bindings, so alone it waits before moving.
    cx.simulate_keystrokes("space");
    assert_eq!(cursor(&ws, cx), (1, 1));
    cx.executor().advance_clock(Duration::from_millis(1100));
    cx.run_until_parked();
    assert_eq!(cursor(&ws, cx), (1, 2));

    // The panels read their keys from a table too.
    cx.simulate_keystrokes("space e");
    cx.run_until_parked();
    cx.simulate_keystrokes("x");
    cx.run_until_parked();
    cx.simulate_keystrokes("x");
    assert_eq!(text(&ws, cx), "to\n");

    // A key bound to a command nobody implements says so.
    cx.update(|_, cx| {
        let keymap = &mut cx.global_mut::<crate::VimGlobal>().0.keymap;
        keymap.bind(MapMode::Normal, "Q", "no.such_command");
    });
    cx.simulate_keystrokes("shift-q");
    assert_eq!(message(cx), "Unknown command: no.such_command");
}

/// Evaluate a form from the command line, and give what the status bar
/// then says: what the form came to, or what went wrong.
fn eval_in(ws: &Entity<Workspace>, source: &str, cx: &mut VisualTestContext) -> String {
    cx.simulate_keystrokes(":");
    cx.simulate_input(&format!("eval {source}"));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| {
        ws.message.clone().unwrap_or_default().to_string()
    })
}

fn decoration_lines(ws: &Entity<Workspace>, group: &str, cx: &mut VisualTestContext) -> Vec<usize> {
    ws.read_with(cx, |ws, cx| {
        ws.active_editor().unwrap().read(cx).decoration_lines(group)
    })
}

#[gpui::test]
fn programs_read_and_edit_the_file(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one two\nthree\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let eval = |source: &str, cx: &mut VisualTestContext| eval_in(&ws, source, cx);

    // Reading: where the cursor is, and what the text says.
    assert_eq!(eval("(cursor)", cx), "(1 1)");
    assert_eq!(eval("(line-count)", cx), "2");
    assert_eq!(eval(r#"(= (buffer-line 2) "three")"#, cx), "true");
    assert_eq!(eval("(buffer-line 3)", cx), "nil");
    assert_eq!(eval(r#"(= (buffer-text '(1 5) '(1 8)) "two")"#, cx), "true");
    assert_eq!(eval("(length (lines (buffer-text)))", cx), "2");
    assert_eq!(eval("(car (visible-lines))", cx), "1");
    assert_eq!(eval("(mode)", cx), "normal");
    assert_eq!(eval("(selection)", cx), "nil");
    assert_eq!(eval("(diagnostics)", cx), "nil");
    assert_eq!(eval("(all-diagnostics)", cx), "nil");

    // Moving: to a place, or to the nearest there is.
    eval("(set-cursor 2 3)", cx);
    assert_eq!(cursor(&ws, cx), (2, 3));
    eval("(set-cursor 99 99)", cx);
    assert_eq!(cursor(&ws, cx), (2, 5));

    // Editing: each a step to undo, and the cursor follows its text.
    eval("(set-cursor 1 5)", cx);
    eval(r#"(insert "2 ")"#, cx);
    assert_eq!(text(&ws, cx), "one 2 two\nthree\n");
    assert_eq!(cursor(&ws, cx), (1, 7));
    eval(r#"(edit '(1 1) '(1 4) "1")"#, cx);
    assert_eq!(text(&ws, cx), "1 2 two\nthree\n");
    assert_eq!(cursor(&ws, cx), (1, 5));
    cx.simulate_keystrokes("u");
    assert_eq!(text(&ws, cx), "one 2 two\nthree\n");
    cx.simulate_keystrokes("u");
    assert_eq!(text(&ws, cx), "one two\nthree\n");
    // Keys, as the keyboard would type them.
    eval(r#"(feed-keys "ggcwONE<Esc>jdd")"#, cx);
    assert_eq!(text(&ws, cx), "ONE two\n");
    assert_eq!(mode(&ws, cx), Mode::Normal);

    // What is selected, asked from a key bound in visual mode.
    lisp(
        r#"(def seen nil)
           (defcommand "user.look" "Note the selection" (fn () (set! seen (list (mode) (selection)))))
           (bind 'visual "Q" "user.look")"#,
        cx,
    );
    cx.simulate_keystrokes("g g v e shift-q");
    cx.run_until_parked();
    assert_eq!(lisp("(car seen)", cx), "visual");
    assert_eq!(lisp(r#"(= (get (nth 1 seen) :text) "ONE")"#, cx), "true");
    assert_eq!(lisp("(get (nth 1 seen) :start)", cx), "(1 1)");
    assert_eq!(lisp("(get (nth 1 seen) :end)", cx), "(1 4)");
    assert_eq!(lisp("(get (nth 1 seen) :kind)", cx), "char");
    cx.simulate_keystrokes("escape ctrl-v l shift-q escape");
    cx.run_until_parked();
    assert_eq!(lisp("(car seen)", cx), "visual-block");
    assert_eq!(lisp("(get (nth 1 seen) :kind)", cx), "block");

    // Mistakes are explained.
    assert_eq!(
        eval("(set-cursor 0 1)", cx),
        "1:1: set-cursor: expected a place, (line column) counted from 1, got (0 1)"
    );
    // With no file there is an empty tab, which is no file.
    cx.simulate_keystrokes(":");
    cx.simulate_input("bd!");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(active_file(&ws, cx), None);
    assert_eq!(eval("(current-file)", cx), "nil");
}

#[gpui::test]
fn an_empty_buffer_stands_in_for_no_file(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n"), ("b.txt", "two\n")]);
    let (ws, cx) = open(&project, &[], cx);
    let tabs = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, _| ws.tabs().len())
    };
    assert_eq!(tabs(&ws, cx), 1);
    assert_eq!(active_file(&ws, cx), None);

    // The keys have an editor to go to: `:e` opens a file, which takes
    // the empty tab's place.
    cx.simulate_keystrokes(": e space a . t x t enter");
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));
    assert_eq!(tabs(&ws, cx), 1);

    // Closing the last file leaves an empty tab again.
    cx.simulate_keystrokes(":");
    cx.simulate_input("bd");
    cx.simulate_keystrokes("enter");
    assert_eq!(tabs(&ws, cx), 1);
    assert_eq!(active_file(&ws, cx), None);

    // Typed in, it is kept: the next file gets a tab of its own.
    cx.simulate_keystrokes("i h i escape");
    assert_eq!(text(&ws, cx), "hi\n");
    cx.simulate_keystrokes(": e space b . t x t enter");
    assert_eq!(active_file(&ws, cx), Some(project.path("b.txt")));
    assert_eq!(tabs(&ws, cx), 2);
}

#[gpui::test]
fn programs_are_told_what_happens_in_the_editor(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\ntwo\n"), ("b.txt", "bee\n")]);
    let hooks = r#"
        (def entered nil) (def moves 0) (def changes 0) (def modes nil) (def written nil)
        (add-hook 'buffer-written (fn (path) (set! written (cons (path-name path) written))))
        (add-hook 'buffer-entered (fn (path) (set! entered (cons (path-name path) entered))))
        (add-hook 'cursor-moved (fn () (set! moves (+ moves 1))))
        (add-hook 'buffer-changed (fn () (set! changes (+ changes 1))))
        (add-hook 'mode-changed (fn (mode) (set! modes (cons mode modes))))"#;
    let (ws, cx) = open_with(&[hooks], &project, &["a.txt"], cx);

    // The file the window opened on.
    assert_eq!(lisp("entered", cx), r#"("a.txt")"#);
    assert_eq!(lisp("modes", cx), "(normal)");
    assert_eq!(lisp("(list moves changes)", cx), "(1 0)");

    cx.simulate_keystrokes("j");
    cx.run_until_parked();
    assert_eq!(lisp("(list moves changes)", cx), "(2 0)");
    // A key that moves nothing tells nothing.
    cx.simulate_keystrokes("j");
    cx.run_until_parked();
    assert_eq!(lisp("(list moves changes)", cx), "(2 0)");

    cx.simulate_keystrokes("x");
    cx.run_until_parked();
    assert_eq!(lisp("(list moves changes)", cx), "(2 1)");
    assert_eq!(text(&ws, cx), "one\nwo\n");

    cx.simulate_keystrokes("i");
    cx.simulate_input("t");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(lisp("modes", cx), "(normal insert normal)");
    assert_eq!(lisp("changes", cx), "2");

    // Written: told once, with its path; a change alone tells nothing.
    assert_eq!(lisp("written", cx), "nil");
    cx.simulate_keystrokes(":");
    cx.simulate_input("w");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(lisp("written", cx), r#"("a.txt")"#);

    // Another file, and back.
    cx.simulate_keystrokes(":");
    cx.simulate_input("e b.txt");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(active_file(&ws, cx), Some(project.path("b.txt")));
    assert_eq!(lisp("(car entered)", cx), r#""b.txt""#);
    cx.simulate_keystrokes("g t");
    cx.run_until_parked();
    assert_eq!(lisp("(car entered)", cx), r#""a.txt""#);
    assert_eq!(lisp("(length entered)", cx), "3");

    // A hook there is not.
    assert!(
        eval_in(&ws, "(add-hook 'cursor-move (fn () nil))", cx)
            .starts_with("1:1: cursor-move is not a hook (")
    );
}

#[gpui::test]
fn programs_decorate_the_file(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\ntwo\nthree\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let eval = |source: &str, cx: &mut VisualTestContext| eval_in(&ws, source, cx);

    let marks = r##"(decorate 'marks (list
        (list :line 1 :sign "!" :color 'warning)
        (list :line 2 :text "the second" :bg "#ff0000")
        (list :start '(3 1) :end '(3 4) :bg 'warning :color 'danger)))"##;
    let marks = marks.split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(eval(&marks, cx), "3");
    assert_eq!(decoration_lines(&ws, "marks", cx), [0, 1, 2]);
    // They are drawn without complaint.
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();

    // They stay on their text as lines come and go above it.
    cx.simulate_keystrokes("g g shift-o");
    cx.simulate_input("zero");
    cx.simulate_keystrokes("escape");
    assert_eq!(decoration_lines(&ws, "marks", cx), [1, 2, 3]);
    cx.simulate_keystrokes("j d d");
    assert_eq!(text(&ws, cx), "zero\ntwo\nthree\n");
    assert_eq!(decoration_lines(&ws, "marks", cx), [1, 1, 2]);
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();

    // A group is replaced as a whole, and others are left alone.
    assert_eq!(
        eval("(decorate 'other (list (list :line 3 :sign \"x\")))", cx),
        "1"
    );
    assert_eq!(
        eval("(decorate 'marks (list (list :line 1 :sign \"y\")))", cx),
        "1"
    );
    assert_eq!(decoration_lines(&ws, "marks", cx), [0]);
    assert_eq!(decoration_lines(&ws, "other", cx), [2]);
    assert_eq!(eval("(decorate 'marks nil)", cx), "0");
    assert_eq!(decoration_lines(&ws, "marks", cx), [] as [usize; 0]);

    // Mistakes are explained, and change nothing.
    assert!(
        eval("(decorate 'other (list (list :sign \"x\")))", cx).starts_with(
            "1:1: decorate: expected a decoration with :line, or with :start and :end"
        )
    );
    assert!(
        eval("(decorate 'other (list (list :line 1 :bg 'no-such)))", cx)
            .starts_with("1:1: bg: no-such is not a color of the theme")
    );
    assert_eq!(decoration_lines(&ws, "other", cx), [2]);
}

/// Parts of a text in colors of their own: those of its syntax, and those
/// of the words a change took.
#[gpui::test]
fn programs_color_parts_of_a_text(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let eval = |source: &str, cx: &mut VisualTestContext| eval_here(&ws, source, cx);

    // The syntax's colors, a list for each line: `fn` is a keyword.
    let said = eval("(highlight \"fn main() {}\n// hi\" \"rust\")", cx);
    assert!(said.starts_with("(((0 2 \"#"), "{said}");
    assert_eq!(
        eval("(length (highlight \"a\nb\nc\" \"src/x.rs\"))", cx),
        "3"
    );
    assert_eq!(eval("(highlight \"x\" \"no such language\")", cx), "nil");

    // What a change took, in chars of each line.
    assert_eq!(
        eval("(diff-words \"let total = 1;\" \"let count = 1;\")", cx),
        "(((4 9)) ((4 9)))"
    );

    // In a tab, `:spans` color parts of a text; nil leaves its own color.
    eval(
        "(open-scratch \"spans\")
         (render-view (text \"abcdef\" :spans (list (list 1 3 'danger) (list 3 4 nil 'selection))))",
        cx,
    );
    cx.run_until_parked();
    let spans = ws.read_with(cx, |ws, cx| {
        ws.active_editor()
            .unwrap()
            .read(cx)
            .decoration_spans("render-view")
    });
    assert_eq!(spans, [(1..3, true, false), (3..4, false, true)]);
    let said = eval("(render-view (text \"x\" :spans (list (list 0))))", cx);
    assert!(said.contains("spans: expected"), "{said}");
}

/// A layout shown as the text of a program's tab: laid out on its cells,
/// what is at the cursor found again, and the cursor kept on its box.
#[gpui::test]
fn programs_lay_a_view_out_in_a_tab(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let eval = |source: &str, cx: &mut VisualTestContext| eval_here(&ws, source, cx);

    // Not in a file's tab.
    assert!(eval("(render-view (text \"x\"))", cx).contains("the tab up is a file's"));

    let program = r#"
      (def commits
        (list (list :hash 'c1 :subject "a long subject that goes on" :who "Ada")
              (list :hash 'c2 :subject "修正：中文標題" :who "段先生")
              (list :hash 'c3 :subject "first" :who "Bo")))
      (defn show (commits)
        (render-view
          (col
            (row :justify 'between (text "Commits" :color 'info) (text "enter show"))
            (grid :columns (list 4 '(grow 1) 'auto) :gap 1
              (map (fn (c)
                     (grid-row :item (get c :hash)
                       (text (str (get c :hash)) :color 'warning)
                       (text (get c :subject) :truncate true)
                       (text (get c :who))))
                   commits)))))
      (open-scratch "log")
      (show commits)"#;
    eval(program, cx);
    // Drawn, and laid out again for the tab's width once that settles.
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    let size = eval("(view-size)", cx);
    let columns: usize = size
        .trim_matches(|c| c == '(' || c == ')')
        .split(' ')
        .next()
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("a size, not {size}"));
    let shown = text(&ws, cx);
    let lines: Vec<&str> = shown.lines().collect();
    assert_eq!(lines.len(), 4, "{shown}");
    // The heading's two ends at the two sides of the tab.
    assert!(
        lines[0].starts_with("Commits") && lines[0].ends_with("enter show"),
        "{shown}"
    );
    assert_eq!(med_layout::width(lines[0]), columns, "{shown}");
    // Who is in a column, whatever the script before it.
    let who = |line: &str, name: &str| {
        med_layout::cell_of(
            line,
            line.find(name).map_or(0, |at| line[..at].chars().count()),
        )
    };
    assert_eq!(who(lines[1], "Ada"), who(lines[2], "段先生"), "{shown}");
    assert_eq!(who(lines[1], "Ada"), who(lines[3], "Bo"), "{shown}");
    assert!(lines[2].contains("修正：中文標題"), "{shown}");
    assert!(!decoration_lines(&ws, "render-view", cx).is_empty());

    // What the cursor is on: a commit's row anywhere along it.
    eval("(set-cursor 3 1)", cx);
    assert_eq!(eval("(view-item)", cx), "c2");
    eval("(set-cursor 3 9)", cx);
    assert_eq!(eval("(view-item)", cx), "c2");
    eval("(set-cursor 1 1)", cx);
    assert_eq!(eval("(view-item)", cx), "nil");
    assert_eq!(eval("(view-items '(1 1) '(3 1))", cx), "(c1 c2)");
    assert_eq!(eval("(view-place 'c3)", cx), "(4 1)");
    assert_eq!(eval("(view-place 'c9)", cx), "nil");

    // Drawn again with the commits the other way round, the cursor is
    // on the same one.
    eval("(set-cursor 3 4)", cx);
    eval("(show (reverse commits))", cx);
    assert_eq!(eval("(view-item)", cx), "c2");
    eval("(set-cursor 4 1)", cx);
    assert_eq!(eval("(view-item)", cx), "c1");
    eval("(show (reverse commits))", cx);
    assert_eq!(cursor(&ws, cx).0, 4);
    eval("(show commits)", cx);
    assert_eq!(cursor(&ws, cx).0, 2);
    assert_eq!(eval("(view-item)", cx), "c1");

    // Narrower, it is laid out again: the long subject is cut shorter.
    let before = text(&ws, cx);
    cx.simulate_resize(gpui::size(px(280.), px(400.)));
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    let after = text(&ws, cx);
    assert_ne!(before, after);
    assert!(after.lines().nth(1).unwrap().contains('…'), "{after}");
    assert_eq!(eval("(view-item)", cx), "c1");

    // A list's rows, its function called for each, with or without where.
    let said = eval(
        "(render-view (rows (list 1 2) (fn (x) (text (str \"n\" x)))))",
        cx,
    );
    assert_eq!(said, "nil");
    assert_eq!(text(&ws, cx), "n1\nn2\n");
    eval(
        "(render-view (rows (list 'a 'b) (fn (x i) (text (str i \":\" x)))))",
        cx,
    );
    assert_eq!(text(&ws, cx), "0:a\n1:b\n");
    eval("(show commits)", cx);

    // Mistakes are explained, and the tab is left as it was.
    let shown = text(&ws, cx);
    assert!(eval("(render-view (grid (grid-row (text \"x\"))))", cx).contains("expected :columns"));
    assert!(eval("(render-view (grid :columns (list 1) (text \"x\")))", cx).contains("grid-row"));
    assert!(eval("(render-view (grid :columns (list 'wide)))", cx).contains("'auto or (grow n)"));
    assert!(eval("(render-view 12)", cx).contains("render-view: expected a layout"));
    assert_eq!(text(&ws, cx), shown);

    // Given text of its own, the tab is a view no more.
    eval("(open-scratch \"log\" \"plain\")", cx);
    assert_eq!(eval("(view-item)", cx), "nil");
    assert!(decoration_lines(&ws, "render-view", cx).is_empty());
}

/// The feed reader of `examples/rss.mlisp`, on feeds that curl reads from
/// the disk rather than from YouTube.
#[gpui::test]
fn the_rss_example_reads_feeds(cx: &mut TestAppContext) {
    let entry = |id: &str, title: &str, date: &str| {
        format!(
            "<entry><title>{title}</title>\
             <link rel=\"alternate\" href=\"https://www.youtube.com/watch?v={id}\"/>\
             <published>{date}T13:49:18+00:00</published>\
             <media:group><media:title>{title}</media:title>\
             <media:description>first line\nsecond &amp; last</media:description>\
             </media:group></entry>"
        )
    };
    let feed = format!(
        "<?xml version=\"1.0\"?><feed><title>The channel</title>{}{}</feed>",
        entry("a1", "Webdev in Jai", "2026-11-14"),
        entry("b2", "C &quot;Strings&quot; &lt;3", "2026-11-05"),
    );
    let project = Project::new(&[("a.txt", "a\n"), ("feed.xml", &feed)]);
    let (_ws, cx) = open_with(&[RSS], &project, &["a.txt"], cx);
    let root = project.0.display();
    lisp(
        &format!(
            "(set! newsticker-feeds (list (list :name \"Local\" :url \"file://{root}/feed.xml\") \
             (list :name \"Gone\" :url \"file://{root}/gone.xml\")))"
        ),
        cx,
    );
    // Hidden: nothing is fetched until it is asked for.
    assert!(!shown("newsticker", cx));
    assert_eq!(lisp("newsticker-fetched", cx), "false");

    cx.simulate_keystrokes(":");
    cx.simulate_input("newsticker");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(shown("newsticker", cx));
    assert!(wait_for(cx, |cx| lisp("newsticker-waiting", cx) == "0"));
    assert_eq!(
        lisp(
            "(map (fn (item) (get item :title)) (newsticker-items-of (first newsticker-feeds)))",
            cx
        ),
        r#"("Webdev in Jai" "C \"Strings\" <3")"#
    );
    assert_eq!(
        lisp("(get (newsticker-current) :date)", cx),
        r#""2026-11-14""#
    );
    assert_eq!(
        lisp("(newsticker-description)", cx),
        r#"("first line" "second & last")"#
    );

    cx.simulate_keystrokes("j");
    cx.run_until_parked();
    assert_eq!(
        lisp("(get (newsticker-current) :link)", cx),
        r#""https://www.youtube.com/watch?v=b2""#
    );
    // The last item stays the last; another feed starts at its first.
    cx.simulate_keystrokes("j l");
    cx.run_until_parked();
    assert_eq!(lisp("(list newsticker-feed newsticker-item)", cx), "(1 0)");
    assert!(
        lisp(
            "(get (newsticker-news-of (newsticker-current-feed)) :error)",
            cx
        )
        .starts_with("\"curl: exit ")
    );

    cx.simulate_keystrokes("q");
    cx.run_until_parked();
    assert!(!shown("newsticker", cx));
}

#[gpui::test]
fn the_todo_example_marks_lines(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n// TODO: two\nthree\n// FIXME four\n")]);
    let (ws, cx) = open_with(&[TODO], &project, &["a.txt"], cx);
    assert_eq!(decoration_lines(&ws, "todo", cx), [3, 1]);
    assert_eq!(lisp("todo-lines", cx), "(2 4)");

    cx.simulate_keystrokes("] shift-t");
    cx.run_until_parked();
    assert_eq!(cursor(&ws, cx), (2, 1));
    cx.simulate_keystrokes("] shift-t");
    cx.run_until_parked();
    assert_eq!(cursor(&ws, cx), (4, 1));
    // Around the end of the file, and back the other way.
    cx.simulate_keystrokes("] shift-t");
    cx.run_until_parked();
    assert_eq!(cursor(&ws, cx), (2, 1));
    cx.simulate_keystrokes("[ shift-t");
    cx.run_until_parked();
    assert_eq!(cursor(&ws, cx), (4, 1));

    // It follows the text as it changes.
    cx.simulate_keystrokes("d d g g shift-o");
    cx.simulate_input("NOTE zero");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "NOTE zero\none\n// TODO: two\nthree\n");
    // Once the typing has paused; until then the signs stay on their text.
    assert_eq!(lisp("todo-lines", cx), "(2 4)");
    assert_eq!(decoration_lines(&ws, "todo", cx), [3, 2]);
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    assert_eq!(lisp("todo-lines", cx), "(1 3)");
    assert_eq!(decoration_lines(&ws, "todo", cx), [2, 0]);
}

#[gpui::test]
fn a_markdown_file_has_a_preview_beside_it(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("README.md", "# Title\n\n- one\n"),
        ("docs/README.md", "# Docs\n"),
        ("b.txt", "b\n"),
    ]);
    let (ws, cx) = open_with(&[], &project, &["README.md"], cx);
    let ex = |line: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(":");
        cx.simulate_input(line);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
    };
    // Each pane, as what it shows, and whether it has the keys.
    let panes = |cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            ws.pane_infos(cx)
                .into_iter()
                .map(|pane| {
                    let shows = match (pane.scratch, pane.path) {
                        (Some(name), _) => name.to_string(),
                        (None, Some(path)) => path.file_name().unwrap().to_string_lossy().into(),
                        (None, None) => String::new(),
                    };
                    (shows, pane.focused)
                })
                .collect::<Vec<_>>()
        })
    };

    // A pane split off to the right, the keys staying with the file.
    cx.simulate_keystrokes("space m");
    cx.run_until_parked();
    assert_eq!(
        panes(cx),
        [
            ("README.md".to_string(), true),
            ("README.md (preview)".to_string(), false)
        ]
    );
    assert_eq!(active_file(&ws, cx), Some(project.path("README.md")));

    // Again, to the preview: its text is the file's.
    cx.simulate_keystrokes("space m");
    cx.run_until_parked();
    assert_eq!(active_file(&ws, cx), None);
    assert_eq!(text(&ws, cx), "# Title\n\n- one\n");
    let preview = ws.read_with(cx, |ws, _| ws.active_editor().unwrap().clone());

    // Back to the file: what is typed there is in the preview at once.
    cx.simulate_keystrokes("space m");
    cx.run_until_parked();
    assert_eq!(active_file(&ws, cx), Some(project.path("README.md")));
    cx.simulate_keystrokes("shift-g o");
    cx.simulate_input("- two");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    let shown = |cx: &mut VisualTestContext| preview.read_with(cx, |preview, _| preview.buf.text());
    assert_eq!(shown(cx), "# Title\n\n- one\n- two\n");

    // The same preview again, and nothing is edited in it.
    cx.simulate_keystrokes("space m");
    cx.run_until_parked();
    assert_eq!(panes(cx).len(), 2);
    cx.simulate_keystrokes("j d d");
    cx.run_until_parked();
    assert!(message(&ws, cx).contains("preview"), "{}", message(&ws, cx));
    cx.simulate_keystrokes("i");
    cx.simulate_input("x");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "# Title\n\n- one\n- two\n");
    assert_eq!(mode(&ws, cx), Mode::Normal);
    // It is no file, and has nowhere to be written.
    ex("w", cx);
    assert!(message(&ws, cx).contains("nowhere"), "{}", message(&ws, cx));
    // `:q` closes it, as any tab, and its pane with it.
    ex("q", cx);
    assert_eq!(panes(cx), [("README.md".to_string(), true)]);

    // A file of the same name elsewhere has a preview of its own.
    cx.simulate_keystrokes("space m");
    cx.run_until_parked();
    ex("e docs/README.md", cx);
    cx.simulate_keystrokes("space m");
    cx.run_until_parked();
    assert_eq!(panes(cx).len(), 3);
    cx.simulate_keystrokes("space m");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "# Docs\n");

    // What is not Markdown has none.
    ex("e b.txt", cx);
    ex("preview", cx);
    assert_eq!(message(&ws, cx), "b.txt is not Markdown");
    assert_eq!(active_file(&ws, cx), Some(project.path("b.txt")));
}

#[gpui::test]
fn edits_from_a_language_server_reach_every_file(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "let old = 1;\nold + old\n"),
        ("b.txt", "use old;\n"),
    ]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    cx.simulate_keystrokes("j $");
    assert_eq!(cursor(&ws, cx), (2, 9));

    let edit = |line: u32, from: u32, to: u32| lsp_types::TextEdit {
        range: lsp_types::Range::new(
            lsp_types::Position::new(line, from),
            lsp_types::Position::new(line, to),
        ),
        new_text: "renamed".to_string(),
    };
    let uri = |name: &str| crate::lsp::path_to_uri(&project.path(name)).unwrap();
    let changes = [
        (
            uri("a.txt"),
            vec![edit(0, 4, 7), edit(1, 0, 3), edit(1, 6, 9)],
        ),
        (uri("b.txt"), vec![edit(0, 4, 7)]),
    ];
    let edit = lsp_types::WorkspaceEdit {
        changes: Some(changes.into_iter().collect()),
        ..Default::default()
    };
    ws.update_in(cx, |ws, window, cx| {
        ws.apply_workspace_edit(edit, window, cx)
    });
    cx.run_until_parked();

    // The open file is edited in its tab, and not written.
    assert_eq!(text(&ws, cx), "let renamed = 1;\nrenamed + renamed\n");
    assert_eq!(project.read("a.txt"), "let old = 1;\nold + old\n");
    // The other on disk.
    assert_eq!(project.read("b.txt"), "use renamed;\n");
    assert_eq!(
        ws.read_with(cx, |ws, _| ws.message.clone()).as_deref(),
        Some("4 change(s) in 2 file(s)")
    );
    // The cursor stayed on its text, and one undo takes it all back.
    assert_eq!(cursor(&ws, cx), (2, 17));
    cx.simulate_keystrokes("u");
    assert_eq!(text(&ws, cx), "let old = 1;\nold + old\n");
}

#[gpui::test]
fn the_new_keys_work_in_a_window(cx: &mut TestAppContext) {
    let source = "\
fn add(left: i32, right: i32) -> i32 {
    left + right
}

fn main() {
    add(1, 2);
}
";
    let project = Project::new(&[("a.rs", source)]);
    let (ws, cx) = open(&project, &["a.rs"], cx);

    // The syntax tree's motions and text objects.
    cx.simulate_keystrokes("] f");
    assert_eq!(cursor(&ws, cx), (5, 1));
    cx.simulate_keystrokes("[ f f l c i a");
    cx.simulate_input("a: u8");
    cx.simulate_keystrokes("escape");
    assert!(text(&ws, cx).starts_with("fn add(a: u8, right: i32) -> i32 {"));
    cx.simulate_keystrokes("u j ] x");
    assert_eq!(mode(&ws, cx), Mode::Visual);
    cx.simulate_keystrokes("escape d a f");
    assert_eq!(text(&ws, cx), "\nfn main() {\n    add(1, 2);\n}\n");
    cx.simulate_keystrokes("u");
    assert_eq!(text(&ws, cx), source);

    // A block, with something put in front of each of its lines.
    cx.simulate_keystrokes("g g ctrl-v j j shift-i");
    cx.simulate_input("// ");
    cx.simulate_keystrokes("escape");
    assert!(
        text(&ws, cx)
            .starts_with("// fn add(left: i32, right: i32) -> i32 {\n//     left + right\n// }\n")
    );
    cx.simulate_keystrokes("u");
    assert_eq!(text(&ws, cx), source);

    // Surround, and a macro: quote a word here, then again further down.
    cx.simulate_keystrokes("g g w q a y s i w \" q");
    assert!(text(&ws, cx).starts_with("fn \"add\"(left"));
    cx.simulate_keystrokes("5 j w @ a");
    assert!(text(&ws, cx).contains("    \"add\"(1, 2);"));
    cx.simulate_keystrokes("d s \" u u u");
    assert_eq!(text(&ws, cx), source);

    // Brackets close as they are typed, but a `'` in Rust is a lifetime's.
    cx.simulate_keystrokes("shift-g shift-o");
    cx.simulate_input("fn f<'a>(x: &[");
    assert_eq!(
        ws.read_with(cx, |ws, cx| ws
            .active_editor()
            .unwrap()
            .read(cx)
            .buf
            .line_string(6)),
        "fn f<'a>(x: &[])"
    );
    cx.simulate_keystrokes("escape");
    assert_eq!(eval_in(&ws, "(set-option 'auto-pairs false)", cx), "nil");
    cx.simulate_keystrokes("c c");
    cx.simulate_input("(");
    cx.simulate_keystrokes("escape");
    assert!(text(&ws, cx).ends_with("(\n}\n"));

    // Marks.
    cx.simulate_keystrokes("g g m a shift-g ' a");
    assert_eq!(cursor(&ws, cx), (1, 1));
}

#[gpui::test]
fn an_edit_makes_and_moves_files(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n"), ("b.txt", "two\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let uri = |name: &str| crate::lsp::path_to_uri(&project.path(name)).unwrap();
    let insert = |name: &str, text: &str| {
        serde_json::json!({
            "textDocument": { "uri": uri(name), "version": null },
            "edits": [{
                "range": { "start": { "line": 0, "character": 0 },
                           "end": { "line": 0, "character": 0 } },
                "newText": text,
            }],
        })
    };
    let apply = |steps: serde_json::Value, cx: &mut VisualTestContext| {
        let edit = serde_json::json!({ "documentChanges": steps });
        let edit: lsp_types::WorkspaceEdit = serde_json::from_value(edit).unwrap();
        let done = ws.update_in(cx, |ws, window, cx| {
            ws.apply_workspace_edit(edit, window, cx)
        });
        cx.run_until_parked();
        done
    };

    // In the order given: a file made and written to, in a directory
    // that is made for it; one moved and then changed where it is; and
    // the one in the tab.
    let done = apply(
        serde_json::json!([
            { "kind": "create", "uri": uri("new/c.txt") },
            insert("new/c.txt", "made\n"),
            { "kind": "rename", "oldUri": uri("b.txt"), "newUri": uri("moved/b.txt") },
            insert("moved/b.txt", "x"),
            insert("a.txt", "A"),
        ]),
        cx,
    );
    assert_eq!(done, (3, 3));
    assert_eq!(
        message(&ws, cx),
        "3 change(s) in 3 file(s), 2 file(s) made or moved"
    );
    assert_eq!(project.read("new/c.txt"), "made\n");
    assert_eq!(project.read("moved/b.txt"), "xtwo\n");
    assert!(!project.path("b.txt").exists());
    assert_eq!(text(&ws, cx), "Aone\n");

    // The tab goes with its file.
    apply(
        serde_json::json!([{ "kind": "rename", "oldUri": uri("a.txt"), "newUri": uri("z.txt") }]),
        cx,
    );
    let path = ws.read_with(cx, |ws, cx| {
        ws.active_editor().unwrap().read(cx).path.clone()
    });
    assert_eq!(path, Some(project.path("z.txt")));

    // Nothing is made or moved over what is there, whatever the edit
    // says: it stops there, unless it says to leave what is there.
    let taken = format!(
        "{}: there is something there already",
        project.path("z.txt").display()
    );
    let over = serde_json::json!({ "overwrite": true });
    for step in [
        serde_json::json!({ "kind": "create", "uri": uri("z.txt"), "options": over }),
        serde_json::json!({ "kind": "rename", "oldUri": uri("new/c.txt"), "newUri": uri("z.txt") }),
    ] {
        let done = apply(serde_json::json!([step, insert("new/c.txt", "no")]), cx);
        assert_eq!((done, message(&ws, cx)), ((0, 0), taken.clone()));
    }
    let keep = serde_json::json!({ "ignoreIfExists": true });
    let done = apply(
        serde_json::json!([
            { "kind": "create", "uri": uri("z.txt"), "options": keep },
            { "kind": "rename", "oldUri": uri("new/c.txt"), "newUri": uri("z.txt"), "options": keep },
            insert("new/c.txt", "yes: "),
        ]),
        cx,
    );
    assert_eq!(
        (done, message(&ws, cx)),
        ((1, 1), "1 change(s) in 1 file(s)".to_string())
    );
    assert_eq!(project.read("new/c.txt"), "yes: made\n");

    // And nothing is deleted.
    let done = apply(
        serde_json::json!([{ "kind": "delete", "uri": uri("new/c.txt") }, insert("new/c.txt", "no")]),
        cx,
    );
    let kept = format!(
        "{}: not deleted, as the edit asks",
        project.path("new/c.txt").display()
    );
    assert_eq!((done, message(&ws, cx)), ((0, 0), kept));
    assert_eq!(project.read("new/c.txt"), "yes: made\n");
}

#[gpui::test]
fn answers_what_a_server_asked(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let editor = ws.read_with(cx, |ws, _| ws.active_editor().unwrap().clone());
    let store = ws.read_with(cx, |ws, _| ws.lsp());
    let answer = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        let args = crate::commands::Args::default();
        ws.update_in(cx, |ws, window, cx| {
            ws.run_command("workspace.lsp_answer", &args, window, cx)
        });
        cx.run_until_parked();
    };
    let titles = |cx: &mut VisualTestContext| editor.read_with(cx, |e, _| e.code_action_titles());
    let waiting = |cx: &mut VisualTestContext| store.read_with(cx, |s, _| s.questions().len());

    answer(&ws, cx);
    assert_eq!(message(&ws, cx), "No language server waits for an answer");
    assert!(titles(cx).is_empty());

    // Two ask: the first is shown, and its answers are not listed until
    // they are asked for, so a key typed meanwhile is the text's.
    let ask = |name: &str, id: u32, cx: &mut VisualTestContext| {
        let params = serde_json::json!({
            "type": 3,
            "message": format!("load {name} again?\nit changed"),
            "actions": [{ "title": "yes" }, { "title": "no" }],
        });
        let asked = store.update(cx, |s, cx| s.ask(name, &id.into(), &params, cx));
        assert!(asked);
        cx.run_until_parked();
    };
    ask("first", 1, cx);
    ask("second", 2, cx);
    let shown = "first asks: load first again?  (:workspace.lsp_answer)";
    assert_eq!(message(&ws, cx), shown);
    cx.simulate_keystrokes("x");
    cx.run_until_parked();
    assert_eq!((text(&ws, cx).as_str(), waiting(cx)), ("ne\n", 2));

    answer(&ws, cx);
    assert_eq!(titles(cx), ["yes", "no", "None of these"]);
    assert_eq!(
        editor.read_with(cx, |e, _| e.menu_heading().map(str::to_string)),
        Some("first: load first again?\nit changed".to_string())
    );
    // Closed, it still waits; chosen, the next is shown.
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!((titles(cx).len(), waiting(cx)), (0, 2));
    answer(&ws, cx);
    cx.simulate_keystrokes("j enter");
    cx.run_until_parked();
    assert_eq!((titles(cx).len(), waiting(cx)), (0, 1));
    let shown = "second asks: load second again?  (:workspace.lsp_answer)";
    assert_eq!(message(&ws, cx), shown);
    answer(&ws, cx);
    cx.simulate_keystrokes("3");
    cx.run_until_parked();
    assert_eq!(waiting(cx), 0);
    assert_eq!(text(&ws, cx), "ne\n");
    let log = store.read_with(cx, |s, _| s.log_text());
    for line in [
        "first [info] load first again?",
        "first [med] asks: yes, no",
        "first [med] answered: no",
        "second [med] answered: none of what it offered",
    ] {
        assert!(log.lines().any(|l| l == line), "{line:?} is not in:\n{log}");
    }
}

#[gpui::test]
fn chooses_a_code_action_and_shows_a_signature(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "call(1, 2)\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let editor = ws.read_with(cx, |ws, _| ws.active_editor().unwrap().clone());
    let uri = crate::lsp::path_to_uri(&project.path("a.txt")).unwrap();

    // Two actions on offer: the second replaces `call` with `sum`.
    let action = |title: &str, name: u32, new_text: &str| {
        let edit = lsp_types::TextEdit {
            range: lsp_types::Range::new(
                lsp_types::Position::new(0, 0),
                lsp_types::Position::new(0, name),
            ),
            new_text: new_text.to_string(),
        };
        lsp_types::CodeActionOrCommand::CodeAction(lsp_types::CodeAction {
            title: title.to_string(),
            edit: Some(lsp_types::WorkspaceEdit {
                changes: Some([(uri.clone(), vec![edit])].into_iter().collect()),
                ..Default::default()
            }),
            ..Default::default()
        })
    };
    let actions = vec![
        action("Call it add", 4, "add"),
        action("Call it sum", 4, "sum"),
    ];
    editor.update(cx, |editor, cx| editor.offer(actions, None, cx));
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    assert_eq!(
        editor.read_with(cx, |editor, _| editor.code_action_titles()),
        ["Call it add", "Call it sum"]
    );
    // While the list is up the keys are its own: `j` moves in it.
    cx.simulate_keystrokes("j enter");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "sum(1, 2)\n");
    assert!(editor.read_with(cx, |editor, _| editor.code_action_titles().is_empty()));
    assert_eq!(cursor(&ws, cx), (1, 1));
    // By its number, or not at all.
    let actions = vec![action("Call it add", 3, "add"), action("Call it f", 3, "f")];
    editor.update(cx, |editor, cx| editor.offer(actions.clone(), None, cx));
    cx.simulate_keystrokes("2");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "f(1, 2)\n");
    editor.update(cx, |editor, cx| editor.offer(actions, None, cx));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(editor.read_with(cx, |editor, _| editor.code_action_titles().is_empty()));
    assert_eq!(text(&ws, cx), "f(1, 2)\n");

    // A signature, with the parameter the cursor is at: named by where it
    // is in the label, or by its text.
    let signature = |parameters: Vec<lsp_types::ParameterLabel>, active: u32| {
        let parameters = parameters
            .into_iter()
            .map(|label| lsp_types::ParameterInformation {
                label,
                documentation: None,
            });
        lsp_types::SignatureHelp {
            signatures: vec![lsp_types::SignatureInformation {
                label: "f(名: i32, b: u8)".to_string(),
                documentation: None,
                parameters: Some(parameters.collect()),
                active_parameter: None,
            }],
            active_signature: Some(0),
            active_parameter: Some(active),
        }
    };
    cx.simulate_keystrokes("i");
    let by_place = vec![
        lsp_types::ParameterLabel::LabelOffsets([2, 8]),
        lsp_types::ParameterLabel::LabelOffsets([10, 15]),
    ];
    editor.update(cx, |editor, cx| {
        editor.offer(Vec::new(), Some(signature(by_place.clone(), 0)), cx)
    });
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let shown = |cx: &mut VisualTestContext| {
        editor.read_with(cx, |editor, _| {
            editor
                .signature_text()
                .map(|(label, active)| (label.to_string(), active.map(str::to_string)))
        })
    };
    assert_eq!(
        shown(cx),
        Some(("f(名: i32, b: u8)".to_string(), Some("名: i32".to_string())))
    );
    editor.update(cx, |editor, cx| {
        editor.offer(Vec::new(), Some(signature(by_place, 1)), cx)
    });
    assert_eq!(shown(cx).unwrap().1.as_deref(), Some("b: u8"));
    let by_text = vec![
        lsp_types::ParameterLabel::Simple("名: i32".to_string()),
        lsp_types::ParameterLabel::Simple("b: u8".to_string()),
    ];
    editor.update(cx, |editor, cx| {
        editor.offer(Vec::new(), Some(signature(by_text, 1)), cx)
    });
    assert_eq!(shown(cx).unwrap().1.as_deref(), Some("b: u8"));
    // It goes when the typing is over.
    cx.simulate_keystrokes("escape");
    assert_eq!(shown(cx), None);
}

#[gpui::test]
fn flash_goes_to_text_on_screen(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one two\nthree two\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let labels = |cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            let editor = ws.active_editor().unwrap().read(cx);
            let found = editor.vim.flash()?;
            Some(
                found
                    .matches
                    .iter()
                    .filter_map(|m| m.label)
                    .collect::<String>(),
            )
        })
    };
    lisp(
        "(do (def seen nil)
             (add-hook 'keys-pending (fn (pending) (set! seen (cons pending seen)))))",
        cx,
    );

    // `s`, some of the text, and the label of the place: both lines are
    // on screen, and drawn with their labels on.
    cx.simulate_keystrokes("s");
    cx.run_until_parked();
    assert_eq!(
        lisp("(car seen)", cx),
        r#"(:tables ("normal") :keys "" :typed "s" :awaiting flash)"#
    );
    cx.simulate_keystrokes("t w");
    cx.run_until_parked();
    assert_eq!(labels(cx).as_deref(), Some("ad"));
    assert_eq!(lisp("(get (car seen) :typed)", cx), r#""stw""#);
    cx.simulate_keystrokes("d");
    cx.run_until_parked();
    assert_eq!(cursor(&ws, cx), (2, 7));
    assert_eq!(labels(cx), None);
    assert_eq!(lisp("(car seen)", cx), "nil");
    // It was a jump.
    cx.simulate_keystrokes("ctrl-o");
    assert_eq!(cursor(&ws, cx), (1, 1));

    // After an operator it is `z`, `s` being surround's there.
    cx.simulate_keystrokes("d z t h");
    cx.run_until_parked();
    assert_eq!(labels(cx).as_deref(), Some("s"));
    cx.simulate_keystrokes("s");
    assert_eq!(text(&ws, cx), "hree two\n");
    cx.simulate_keystrokes("y s i w )");
    assert_eq!(text(&ws, cx), "(hree) two\n");

    // The key is a binding like any other.
    lisp(
        r#"(do (unbind 'normal "s") (bind 'normal "gs" "motion.flash"))"#,
        cx,
    );
    cx.simulate_keystrokes("g s t w enter");
    assert_eq!(cursor(&ws, cx), (1, 8));
}

#[gpui::test]
fn flash_finds_selects_nodes_and_works_elsewhere(cx: &mut TestAppContext) {
    let source = "fn main() {\n    add(one, two);\n}\n";
    let project = Project::new(&[("a.rs", source)]);
    let (ws, cx) = open(&project, &["a.rs"], cx);
    // What is marked: where each place starts and ends, and its label.
    let marked = |cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            let editor = ws.active_editor().unwrap().read(cx);
            let view = editor.vim.flash()?;
            let places = view.matches.iter().map(|m| (m.start, m.end, m.label));
            Some((places.collect::<Vec<_>>(), view.dim, view.nodes))
        })
    };

    // `f` looks on the lines below as well, and marks where it could go
    // next; its key goes there, `F` back.
    cx.simulate_keystrokes("f o");
    cx.run_until_parked();
    assert_eq!(cursor(&ws, cx), (2, 9));
    assert_eq!(marked(cx), Some((vec![(27, 28, None)], (21, 32), false)));
    cx.simulate_keystrokes("f");
    assert_eq!(cursor(&ws, cx), (2, 16));
    cx.simulate_keystrokes("shift-f");
    cx.run_until_parked();
    assert_eq!(cursor(&ws, cx), (2, 9));
    cx.simulate_keystrokes("l h");
    assert_eq!(marked(cx), None);

    // `S`: the syntax nodes around the cursor, from the name out, with
    // their labels drawn beside them.
    cx.simulate_keystrokes("shift-s");
    cx.run_until_parked();
    let (nodes, dim, in_text) = marked(cx).expect("the nodes are labelled");
    assert_eq!((dim, in_text), ((0, 0), true));
    assert_eq!(
        nodes[..3],
        [
            (20, 23, Some('a')),
            (19, 29, Some('s')),
            (16, 29, Some('d'))
        ]
    );
    cx.simulate_keystrokes("s");
    assert_eq!(mode(&ws, cx), Mode::Visual);
    let selected = ws.read_with(cx, |ws, cx| {
        let editor = ws.active_editor().unwrap().read(cx);
        editor.vim.selection(&editor.buf)
    });
    assert_eq!(selected, Some((19, 29)));
    cx.simulate_keystrokes("escape g g");

    // After an operator, the node is what it acts on.
    cx.simulate_keystrokes("f o d shift-s a");
    assert_eq!(text(&ws, cx), "fn main() {\n    add(, two);\n}\n");
    cx.simulate_keystrokes("u g g");

    // `r` after an operator: it goes to work where the text is, and the
    // cursor comes back.
    cx.simulate_keystrokes("d r t w");
    cx.run_until_parked();
    assert_eq!(
        marked(cx).map(|(places, ..)| places),
        Some(vec![(25, 27, Some('a'))])
    );
    cx.simulate_keystrokes("a");
    assert_eq!(cursor(&ws, cx), (2, 14));
    cx.simulate_keystrokes("i w");
    assert_eq!(text(&ws, cx), "fn main() {\n    add(one, );\n}\n");
    assert_eq!(cursor(&ws, cx), (1, 1));
}

fn message(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    workspace.read_with(cx, |ws, _| {
        ws.message.clone().unwrap_or_default().to_string()
    })
}

fn dirty(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    workspace.read_with(cx, |ws, cx| ws.active_editor().unwrap().read(cx).is_dirty())
}

fn tab_titles(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    workspace.read_with(cx, |ws, cx| {
        ws.tabs().iter().map(|tab| tab.title(cx)).collect()
    })
}

#[gpui::test]
fn programs_change_what_is_on_disk(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        ("b.txt", "b\n"),
        (".gitignore", "ignored.txt\n"),
        ("ignored.txt", "i\n"),
    ]);
    let (_, cx) = open(&project, &[], cx);
    let at = |name: &str| format!("\"{}\"", project.path(name).display());

    // Nothing is put in the place of another file.
    let said = lisp(
        &format!("(rename-file {} {})", at("a.txt"), at("b.txt")),
        cx,
    );
    assert!(said.contains("there is something there already"), "{said}");
    assert_eq!(
        (project.read("a.txt"), project.read("b.txt")),
        ("a\n".into(), "b\n".into())
    );
    assert_eq!(
        lisp(
            &format!("(rename-file {} {})", at("a.txt"), at("c.txt")),
            cx
        ),
        "nil"
    );
    assert_eq!(project.read("c.txt"), "a\n");
    assert_eq!(
        lisp(&format!("(file-exists? {})", at("a.txt")), cx),
        "false"
    );

    assert_eq!(lisp(&format!("(make-dir {})", at("d/e")), cx), "nil");
    assert_eq!(lisp(&format!("(dir? {})", at("d/e")), cx), "true");
    assert_eq!(lisp(&format!("(dir? {})", at("c.txt")), cx), "false");
    assert_eq!(lisp(&format!("(delete-file {})", at("d")), cx), "nil");
    assert!(!project.path("d").exists());
    let said = lisp(&format!("(delete-file {})", at("d")), cx);
    assert!(said.contains("there is nothing there"), "{said}");

    // What git ignores is listed only when asked for.
    let names = |all: &str, cx: &mut VisualTestContext| {
        let dir = format!("\"{}\"", project.0.display());
        lisp(
            &format!("(map (fn (e) (get e :name)) (list-dir {dir} {all}))"),
            cx,
        )
    };
    assert_eq!(names("false", cx), r#"(".gitignore" "b.txt" "c.txt")"#);
    assert_eq!(
        names("true", cx),
        r#"(".gitignore" "b.txt" "c.txt" "ignored.txt")"#
    );
}

#[gpui::test]
fn programs_copy_link_and_look_at_files(cx: &mut TestAppContext) {
    let project = Project::new(&[("d/a.txt", "a\n"), ("d/e/b.txt", "b\n"), ("c.txt", "c\n")]);
    let (_, cx) = open(&project, &[], cx);
    let at = |name: &str| format!("\"{}\"", project.path(name).display());
    let info = |name: &str, field: &str, cx: &mut VisualTestContext| {
        lisp(&format!("(get (file-info {}) :{field})", at(name)), cx)
    };

    assert_eq!(lisp(&format!("(file-info {})", at("none")), cx), "nil");
    assert_eq!(info("d/a.txt", "kind", cx), "file");
    assert_eq!(info("d/a.txt", "size", cx), "2");
    assert_eq!(info("d", "kind", cx), "dir");
    assert_eq!(info("d", "dir", cx), "true");

    // Permissions, as a number or as chmod's digits.
    assert_eq!(
        lisp(&format!("(set-file-mode {} \"640\")", at("d/a.txt")), cx),
        "nil"
    );
    assert_eq!(info("d/a.txt", "mode", cx), (0o640).to_string());
    assert_eq!(
        lisp(&format!("(set-file-mode {} 420)", at("d/a.txt")), cx),
        "nil"
    );
    assert_eq!(info("d/a.txt", "mode", cx), (0o644).to_string());

    // A link is itself, and points where it was told to.
    assert_eq!(
        lisp(&format!("(make-link \"a.txt\" {})", at("d/to-a")), cx),
        "nil"
    );
    assert_eq!(info("d/to-a", "kind", cx), "link");
    assert_eq!(info("d/to-a", "target", cx), "\"a.txt\"");
    assert_eq!(info("d/to-a", "dir", cx), "false");
    let said = lisp(&format!("(make-link \"a.txt\" {})", at("d/to-a")), cx);
    assert!(said.contains("exists"), "{said}");
    assert_eq!(
        lisp(
            &format!("(make-link {} {} true)", at("c.txt"), at("hard.txt")),
            cx
        ),
        "nil"
    );
    assert_eq!(info("c.txt", "links", cx), "2");

    // A directory is copied with all in it, links as links, and the times.
    assert_eq!(
        lisp(&format!("(copy-file {} {})", at("d"), at("copy")), cx),
        "nil"
    );
    assert_eq!(project.read("copy/a.txt"), "a\n");
    assert_eq!(project.read("copy/e/b.txt"), "b\n");
    assert_eq!(info("copy/to-a", "target", cx), "\"a.txt\"");
    assert_eq!(
        info("copy/a.txt", "modified", cx),
        info("d/a.txt", "modified", cx)
    );
    let said = lisp(
        &format!("(copy-file {} {})", at("c.txt"), at("d/a.txt")),
        cx,
    );
    assert!(said.contains("there is something there already"), "{said}");
    assert_eq!(project.read("d/a.txt"), "a\n");
    let said = lisp(&format!("(copy-file {} {})", at("d"), at("d/e/d")), cx);
    assert!(said.contains("cannot be copied into itself"), "{said}");
    assert!(!project.path("d/e/d").exists());

    // In the background, and the function is told how it went.
    lisp("(def copied 'waiting)", cx);
    lisp(
        &format!(
            "(copy-file {} {} (fn (problem) (set! copied problem)))",
            at("c.txt"),
            at("later.txt")
        ),
        cx,
    );
    assert!(wait_for(cx, |cx| lisp("copied", cx) != "waiting"));
    assert_eq!(lisp("copied", cx), "nil");
    assert_eq!(project.read("later.txt"), "c\n");

    // Gone for good, a link without what it points to.
    assert_eq!(
        lisp(&format!("(delete-file {} true)", at("copy/to-a")), cx),
        "nil"
    );
    assert!(project.path("copy/a.txt").exists());
    assert_eq!(
        lisp(&format!("(delete-file {} true)", at("copy")), cx),
        "nil"
    );
    assert!(!project.path("copy").exists());
}

#[gpui::test]
fn programs_run_programs_and_match_text(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n")]);
    let (_, cx) = open(&project, &[], cx);

    let dir = format!("\"{}\"", project.0.display());
    lisp("(def ran 'waiting)", cx);
    lisp(
        &format!(
            r#"(spawn "sh" (list "-c" "ls a.txt; echo wrong >&2; exit 3") {dir}
                 (fn (done problem) (set! ran (list done problem))))"#
        ),
        cx,
    );
    assert!(wait_for(cx, |cx| lisp("ran", cx) != "waiting"));
    assert_eq!(
        lisp("ran", cx),
        r#"((:status 3 :out "a.txt\n" :err "wrong\n") nil)"#
    );

    lisp("(set! ran 'waiting)", cx);
    lisp(
        &format!(
            r#"(spawn "no-such-program-at-all" nil {dir}
                 (fn (done problem) (set! ran (list done problem))))"#
        ),
        cx,
    );
    assert!(wait_for(cx, |cx| lisp("ran", cx) != "waiting"));
    assert!(
        lisp("ran", cx).starts_with("(nil \"no-such-program-at-all: "),
        "{}",
        lisp("ran", cx)
    );

    assert_eq!(
        lisp(r#"(regex-match "(\\w+)\\.(rs)?(txt)?$" "dir/main.rs")"#, cx),
        r#"("main.rs" "main" "rs" nil)"#
    );
    assert_eq!(lisp(r#"(regex-match "^x" "main.rs")"#, cx), "nil");
    assert_eq!(
        lisp(
            r#"(regex-replace "(\\w+)\\.txt" "a.txt b.txt" "${1}.md")"#,
            cx
        ),
        r#""a.md b.md""#
    );
    let wrong = cx.update(|_, cx| crate::script::eval(r#"(regex-match "(" "x")"#, cx));
    assert!(wrong.is_err());
}

#[gpui::test]
fn renames_files_by_editing_a_listing(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        ("b.txt", "b\n"),
        ("dir/inner.txt", "inner\n"),
        ("z.txt", "z\n"),
    ]);
    let (ws, cx) = open_with(&[DIRED], &project, &["a.txt"], cx);
    let listing = format!("{}/", project.0.display());
    let editing = format!("(dired-editing? \"{}\")", project.0.display());

    // space - lists the directory of the file, the cursor on its line.
    cx.simulate_keystrokes("space -");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "dir/\na.txt\nb.txt\nz.txt\n");
    assert_eq!(cursor(&ws, cx), (2, 1));
    assert_eq!(tab_titles(&ws, cx), ["a.txt", listing.as_str()]);
    assert_eq!(active_file(&ws, cx), None);

    // i edits the names. A new name renames, one with / moves; the tab of
    // a.txt goes with it, and the listing is not edited any more.
    cx.simulate_keystrokes("i");
    assert_eq!(lisp(&editing, cx), "true");
    cx.simulate_keystrokes("c c");
    cx.simulate_input("c.txt");
    cx.simulate_keystrokes("escape shift-g c c");
    cx.simulate_input("dir/sub/z.txt");
    cx.simulate_keystrokes("escape");
    assert!(dirty(&ws, cx));
    cx.simulate_keystrokes(": w enter");
    cx.run_until_parked();
    assert_eq!(message(&ws, cx), "2 renamed, 0 to the trash");
    assert_eq!(project.read("c.txt"), "a\n");
    assert_eq!(project.read("dir/sub/z.txt"), "z\n");
    assert!(!project.path("a.txt").exists() && !project.path("z.txt").exists());
    assert_eq!(text(&ws, cx), "dir/\nb.txt\nc.txt\n");
    assert!(!dirty(&ws, cx));
    assert_eq!(lisp(&editing, cx), "false");
    assert_eq!(tab_titles(&ws, cx), ["c.txt", listing.as_str()]);

    // What cannot all be done is not done at all, and stays to be fixed.
    cx.simulate_keystrokes("i");
    let refused = |keys: &str, typed: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.simulate_input(typed);
        cx.simulate_keystrokes("escape : w enter");
        cx.run_until_parked();
        let said = message(&ws, cx);
        assert!(dirty(&ws, cx), "{said}");
        cx.simulate_keystrokes("u");
        assert_eq!(text(&ws, cx), "dir/\nb.txt\nc.txt\n");
        said
    };
    assert_eq!(
        refused("g g j o", "new.txt", cx),
        "4 lines for 3 files: change names in place, and empty a line to delete"
    );
    assert_eq!(
        refused("g g j c c", "c.txt", cx),
        "c.txt is another line's: rename it first, then this"
    );
    assert_eq!(
        refused("g g j c c", "dir/inner.txt", cx),
        "dir/inner.txt is there already"
    );
    assert!(project.path("b.txt").exists());
    assert_eq!(lisp(&editing, cx), "true");

    // An empty line is a file for the trash, after :w!.
    cx.simulate_keystrokes("g g j c c escape : w enter");
    cx.run_until_parked();
    assert_eq!(message(&ws, cx), "1 to the trash: :w! to do it");
    assert!(project.path("b.txt").exists());
    cx.simulate_keystrokes(": w ! enter");
    cx.run_until_parked();
    assert_eq!(message(&ws, cx), "0 renamed, 1 to the trash");
    assert!(!project.path("b.txt").exists());
    assert_eq!(text(&ws, cx), "dir/\nc.txt\n");

    // C-c C-k gives the changes up; C-x C-s writes them, as :w.
    cx.simulate_keystrokes("i g g j c c");
    cx.simulate_input("lost.txt");
    cx.simulate_keystrokes("escape ctrl-c ctrl-k");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "dir/\nc.txt\n");
    assert!(!dirty(&ws, cx));
    assert_eq!(lisp(&editing, cx), "false");
    cx.simulate_keystrokes("ctrl-x ctrl-q");
    assert_eq!(lisp(&editing, cx), "true", "{}", message(&ws, cx));
    cx.simulate_keystrokes("c c");
    cx.simulate_input("e.txt");
    cx.simulate_keystrokes("escape ctrl-x ctrl-s");
    cx.run_until_parked();
    assert_eq!(message(&ws, cx), "1 renamed, 0 to the trash");
    assert_eq!(text(&ws, cx), "dir/\ne.txt\n");

    // Enter goes into a directory, and - back up to it: keys of the
    // listing's own. Each in a tab of its own, for :wq below.
    lisp("(set! dired-reuse-tab false)", cx);
    cx.simulate_keystrokes("g g enter");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "sub/\ninner.txt\n");
    cx.simulate_keystrokes("-");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "dir/\ne.txt\n");
    assert_eq!(cursor(&ws, cx), (1, 1));
    // On a file, enter opens it, where - and enter are vim's again.
    cx.simulate_keystrokes("j enter");
    cx.run_until_parked();
    assert_eq!(active_file(&ws, cx), Some(project.path("e.txt")));
    cx.simulate_keystrokes("-");
    cx.run_until_parked();
    assert_eq!(active_file(&ws, cx), Some(project.path("e.txt")));

    // :wq writes what the listing had, though another tab is up by the
    // time the program runs: here e.txt, as many lines long.
    cx.simulate_keystrokes("space -");
    cx.run_until_parked();
    cx.simulate_keystrokes("i j c c");
    cx.simulate_input("d.txt");
    cx.simulate_keystrokes("escape : w q enter");
    cx.run_until_parked();
    assert_eq!(message(&ws, cx), "1 renamed, 0 to the trash");
    assert_eq!(project.read("d.txt"), "a\n");
    // The listing of dir is still there.
    let inner = format!("{listing}dir/");
    assert_eq!(tab_titles(&ws, cx), ["d.txt", inner.as_str()]);

    // A listing with nothing unsaved is no reason not to quit.
    cx.simulate_keystrokes("space -");
    cx.run_until_parked();
    cx.simulate_keystrokes(": q a enter");
    cx.run_until_parked();
    assert!(!message(&ws, cx).starts_with("Unsaved"));
}

#[gpui::test]
fn a_listing_keeps_what_is_not_written(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        ("dir/inner.txt", "inner\n"),
        ("sp ", "s\n"),
    ]);
    let seen = "(def seen nil)
                (add-hook 'keys-pending (fn (p) (when p (set! seen (get p :tables)))))";
    let (ws, cx) = open_with(&[DIRED, seen], &project, &["a.txt"], cx);
    cx.simulate_keystrokes("space -");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "dir/\na.txt\nsp \n");
    // A half-typed command in a listing is looked up in its keys first.
    cx.simulate_keystrokes("g");
    cx.run_until_parked();
    assert_eq!(lisp("seen", cx), r#"("dired" "normal")"#);
    cx.simulate_keystrokes("escape");

    // Not being edited, the listing stays as it is, whatever vim's keys
    // do to it.
    cx.simulate_keystrokes("A");
    cx.run_until_parked();
    assert_eq!(
        message(&ws, cx),
        "The listing is not edited: i edits the names"
    );
    cx.simulate_keystrokes("g U U");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "dir/\na.txt\nsp \n");
    assert!(!dirty(&ws, cx));
    assert_eq!(mode(&ws, cx), Mode::Normal);
    // Nor is it typed into.
    cx.simulate_keystrokes("g I");
    cx.run_until_parked();
    assert_eq!(mode(&ws, cx), Mode::Normal);
    cx.simulate_input("zz");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "dir/\na.txt\nsp \n");
    // The details and marks are drawn without complaint.
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();

    // Going to another listing and back leaves an edit that is not
    // written, still being edited.
    cx.simulate_keystrokes("g g enter");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "inner.txt\n");
    cx.simulate_keystrokes("i c c");
    cx.simulate_input("x.txt");
    cx.simulate_keystrokes("escape space -");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "dir/\na.txt\nsp \n");
    // The listing above is not being edited: its keys are dired's.
    cx.simulate_keystrokes("g g enter");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "x.txt\n");
    assert!(dirty(&ws, cx));
    cx.simulate_keystrokes(": w enter");
    cx.run_until_parked();
    assert_eq!(message(&ws, cx), "1 renamed, 0 to the trash");
    assert_eq!(project.read("dir/x.txt"), "inner\n");
    cx.simulate_keystrokes("-");
    cx.run_until_parked();
    assert_eq!(cursor(&ws, cx), (1, 1));
    cx.simulate_keystrokes("j i c c");
    cx.simulate_input("b.txt");
    cx.simulate_keystrokes("escape");

    // A name with a space at its end is left as it is.
    cx.simulate_keystrokes(": w enter");
    cx.run_until_parked();
    assert_eq!(message(&ws, cx), "1 renamed, 0 to the trash");
    assert_eq!(project.read("b.txt"), "a\n");
    assert_eq!(project.read("sp "), "s\n");
    assert_eq!(text(&ws, cx), "dir/\nb.txt\nsp \n");
}

#[gpui::test]
fn a_listing_goes_down_and_up_in_its_own_tab(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        ("dir/inner.txt", "inner\n"),
        ("dir/sub/deep.txt", "deep\n"),
    ]);
    let (ws, cx) = open_with(&[DIRED], &project, &["a.txt"], cx);
    let root = format!("{}/", project.0.display());
    let titles = |cx: &mut VisualTestContext| tab_titles(&ws, cx);

    cx.simulate_keystrokes("space -");
    cx.run_until_parked();
    assert_eq!(titles(cx), ["a.txt".to_string(), root.clone()]);

    // Names edited and given up leave the listing something to undo.
    cx.simulate_keystrokes("i g g c c");
    cx.simulate_input("x");
    cx.simulate_keystrokes("escape ctrl-c ctrl-k");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "dir/\na.txt\n");

    // Down, and down again, in the same tab.
    cx.simulate_keystrokes("g g enter");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "sub/\ninner.txt\n");
    assert_eq!(titles(cx), ["a.txt".to_string(), format!("{root}dir/")]);
    // Undo, as wdired, does not bring back the listing above, whose names
    // :w would give these files.
    cx.simulate_keystrokes("i u u u");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "sub/\ninner.txt\n");
    cx.simulate_keystrokes("escape ctrl-c ctrl-k");
    cx.run_until_parked();
    cx.simulate_keystrokes("g g enter");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "deep.txt\n");
    assert_eq!(titles(cx), ["a.txt".to_string(), format!("{root}dir/sub/")]);

    // Up, the cursor on the directory come from.
    cx.simulate_keystrokes("- -");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "dir/\na.txt\n");
    assert_eq!(cursor(&ws, cx), (1, 1));
    assert_eq!(titles(cx), ["a.txt".to_string(), root.clone()]);

    // A file opens in its tab, the listing staying.
    cx.simulate_keystrokes("j enter");
    cx.run_until_parked();
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));
    assert_eq!(titles(cx), ["a.txt".to_string(), root.clone()]);

    // Without dired-reuse-tab, a directory has a tab of its own.
    lisp("(set! dired-reuse-tab false)", cx);
    cx.simulate_keystrokes("space - g g enter");
    cx.run_until_parked();
    assert_eq!(
        titles(cx),
        ["a.txt".to_string(), root.clone(), format!("{root}dir/")]
    );
}

#[gpui::test]
fn a_listing_goes_between_directories_and_marks_a_count(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        ("d1/x", "x\n"),
        ("d2/x", "x\n"),
        ("d3/x", "x\n"),
    ]);
    let (ws, cx) = open_with(&[DIRED], &project, &["a.txt"], cx);
    let dir = format!("\"{}\"", project.0.display());
    cx.simulate_keystrokes("space -");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "d1/\nd2/\nd3/\na.txt\n");
    assert_eq!(cursor(&ws, cx), (4, 1));
    let run = |command: &str, cx: &mut VisualTestContext| {
        eval_here(&ws, &format!("(run \"dired.{command}\")"), cx);
        cursor(&ws, cx).0
    };

    // The directory before, and after; none past the last or the first.
    assert_eq!(run("prev_dir", cx), 3);
    assert_eq!(run("prev_dir", cx), 2);
    assert_eq!(run("next_dir", cx), 3);
    assert_eq!(run("next_dir", cx), 3);
    assert_eq!(message(&ws, cx), "No more directories");
    cx.simulate_keystrokes("g g");
    assert_eq!(run("prev_dir", cx), 1);

    // A count marks as many lines, and stops at the last.
    cx.simulate_keystrokes("j 2 m");
    let marked = format!("(dired-names (dired-marked {dir} \"*\"))");
    assert_eq!(lisp(&marked, cx), r#"("d2" "d3")"#);
    assert_eq!(cursor(&ws, cx), (4, 1));
    cx.simulate_keystrokes("g g 9 m");
    assert_eq!(lisp(&marked, cx), r#"("d1" "d2" "d3" "a.txt")"#);
    assert_eq!(cursor(&ws, cx), (4, 1));
}

#[gpui::test]
fn a_listing_marks_files_and_does_things_to_them(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        ("b.txt", "bb\n"),
        ("c.rs", "c\n"),
        ("dir/inner.txt", "inner\n"),
        ("old~", "o\n"),
    ]);
    let (ws, cx) = open_with(&[DIRED], &project, &["a.txt"], cx);
    let dir = format!("\"{}\"", project.0.display());
    let marked = |mark: &str, cx: &mut VisualTestContext| {
        lisp(
            &format!("(dired-names (dired-marked {dir} \"{mark}\"))"),
            cx,
        )
    };
    let answer = |typed: &str, cx: &mut VisualTestContext| {
        cx.run_until_parked();
        assert!(shown("dired-prompt", cx));
        cx.simulate_input(typed);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
    };
    let to = |line: usize, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(&format!("{line} shift-g"));
    };
    cx.simulate_keystrokes("space -");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "dir/\na.txt\nb.txt\nc.rs\nold~\n");

    // m marks and goes on; t turns the marks around; U takes them off.
    cx.simulate_keystrokes("m m");
    assert_eq!(marked("*", cx), r#"("a.txt" "b.txt")"#);
    assert_eq!(cursor(&ws, cx), (4, 1));
    assert!(decoration_lines(&ws, "dired", cx).len() > 5);
    cx.simulate_keystrokes("t");
    assert_eq!(marked("*", cx), r#"("dir" "c.rs" "old~")"#);
    cx.simulate_keystrokes("U");
    assert_eq!(marked("*", cx), "nil");
    cx.simulate_keystrokes("* /");
    assert_eq!(marked("*", cx), r#"("dir")"#);
    cx.simulate_keystrokes("U % m");
    answer("\\.txt$", cx);
    assert_eq!(marked("*", cx), r#"("a.txt" "b.txt")"#);

    // C copies the marked files: into a directory, as there are two.
    cx.simulate_keystrokes("C");
    answer("dir", cx);
    assert!(wait_for(cx, |_| project.path("dir/b.txt").exists()));
    assert_eq!(project.read("dir/a.txt"), "a\n");
    assert!(wait_for(cx, |cx| message(&ws, cx) == "copied 2"));

    // R renames the file on the line, with nothing marked.
    cx.simulate_keystrokes("U");
    to(4, cx);
    cx.simulate_keystrokes("R");
    answer("renamed.rs", cx);
    assert_eq!(message(&ws, cx), "renamed 1");
    assert_eq!(project.read("renamed.rs"), "c\n");
    assert_eq!(text(&ws, cx), "dir/\na.txt\nb.txt\nold~\nrenamed.rs\n");

    // ~ flags the backups, and x deletes the flagged, once told y.
    cx.simulate_keystrokes("~");
    assert_eq!(marked("D", cx), r#"("old~")"#);
    cx.simulate_keystrokes("x");
    answer("n", cx);
    assert!(project.path("old~").exists());
    cx.simulate_keystrokes("x");
    answer("y", cx);
    assert!(!project.path("old~").exists());
    assert_eq!(text(&ws, cx), "dir/\na.txt\nb.txt\nrenamed.rs\n");

    // M sets permissions, S makes a link, + a directory.
    to(2, cx);
    cx.simulate_keystrokes("M");
    answer("600", cx);
    assert_eq!(
        lisp(
            &format!(
                "(get (file-info \"{}\") :mode)",
                project.path("a.txt").display()
            ),
            cx
        ),
        "384"
    );
    cx.simulate_keystrokes("S");
    answer("link.txt", cx);
    assert_eq!(
        lisp(
            &format!(
                "(get (file-info \"{}\") :target)",
                project.path("link.txt").display()
            ),
            cx
        ),
        format!("\"{}\"", project.path("a.txt").display())
    );
    cx.simulate_keystrokes("+");
    answer("made", cx);
    assert!(project.path("made").is_dir());
    // c makes an empty file, and the directories it is in; never one in
    // the place of a file that is there.
    cx.simulate_keystrokes("c");
    answer("new/empty.txt", cx);
    assert_eq!(std::fs::read(project.path("new/empty.txt")).unwrap(), b"");
    assert!(text(&ws, cx).lines().any(|line| line == "new/"));
    cx.simulate_keystrokes("c");
    answer("a.txt", cx);
    assert_eq!(project.read("a.txt"), "a\n");

    // ! runs a shell command on the file, ? standing for it.
    to(
        lisp(&format!("(dired-line-of {dir} \"b.txt\")"), cx)
            .parse()
            .unwrap(),
        cx,
    );
    cx.simulate_keystrokes("!");
    answer("echo ? is here", cx);
    assert!(wait_for(cx, |cx| message(&ws, cx) == "b.txt is here"));

    // D deletes the file on the line.
    cx.simulate_keystrokes("D");
    answer("y", cx);
    assert!(!project.path("b.txt").exists());
    assert!(!shown("dired-prompt", cx));
}

#[gpui::test]
fn space_d_lists_the_directory_at_a_typed_path(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n"), ("dir/inner.txt", "inner\n")]);
    let (ws, cx) = open_with(&[DIRED], &project, &["a.txt"], cx);
    let listing = format!("{}/dir/", project.0.display());
    let ask = |typed: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes("space d");
        cx.run_until_parked();
        assert!(shown("dired-prompt", cx));
        cx.simulate_input(typed);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
    };

    // The prompt starts at the file's directory; what is typed goes on it.
    ask("dir/", cx);
    assert!(!shown("dired-prompt", cx));
    assert_eq!(text(&ws, cx), "inner.txt\n");
    assert_eq!(tab_titles(&ws, cx), ["a.txt", listing.as_str()]);

    // From a listing, it starts at the listing's; a path to nothing is said so.
    ask("nope", cx);
    assert_eq!(
        message(&ws, cx),
        format!("{listing}nope is not a directory")
    );
    assert_eq!(text(&ws, cx), "inner.txt\n");
}

#[gpui::test]
fn a_listing_says_what_ls_says(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n")]);
    let (_, cx) = open_with(&[DIRED], &project, &["a.txt"], cx);
    let lisp = |source: &str, cx: &mut VisualTestContext| lisp(source, cx);

    let mode = |kind: &str, mode: u32, cx: &mut VisualTestContext| {
        lisp(
            &format!("(dired-mode-string (list :kind '{kind} :mode {mode}))"),
            cx,
        )
    };
    assert_eq!(mode("file", 0o644, cx), "\"-rw-r--r--\"");
    assert_eq!(mode("file", 0o4755, cx), "\"-rwsr-xr-x\"");
    assert_eq!(mode("dir", 0o1777, cx), "\"drwxrwxrwt\"");
    assert_eq!(mode("link", 0o2644, cx), "\"lrw-r-Sr--\"");

    let size = |bytes: u64, cx: &mut VisualTestContext| lisp(&format!("(dired-size {bytes})"), cx);
    assert_eq!(size(0, cx), "\"0\"");
    assert_eq!(size(1023, cx), "\"1023\"");
    assert_eq!(size(1536, cx), "\"1.5K\"");
    assert_eq!(size(10240, cx), "\"10K\"");
    assert_eq!(size(1 << 20, cx), "\"1.0M\"");

    let date = |seconds: i64, cx: &mut VisualTestContext| {
        lisp(
            &format!("(do (set! dired-utc-offset 0) (dired-date {seconds}))"),
            cx,
        )
    };
    assert_eq!(date(0, cx), "\"1970-01-01 00:00\"");
    assert_eq!(date(951_868_800, cx), "\"2000-03-01 00:00\"");
    assert_eq!(date(1_709_210_040, cx), "\"2024-02-29 12:34\"");
    assert_eq!(lisp("(dired-offset \"+0800\")", cx), "28800");
    assert_eq!(lisp("(dired-offset \"-0530\")", cx), "-19800");

    // The columns line up, past the longest name.
    lisp(
        "(set! dired-users (list \"501\" \"me\")) (set! dired-groups (list \"20\" \"staff\"))",
        cx,
    );
    assert_eq!(
        lisp(
            "(dired-details (list
               (list :name \"a\" :kind 'file :mode 420 :links 1 :uid 501 :gid 20 :size 2 :modified 0)
               (list :name \"dir\" :kind 'dir :dir true :mode 493 :links 12 :uid 0 :gid 20 :size 384 :modified 0)
               (list :name \"to\" :kind 'link :mode 493 :links 1 :uid 501 :gid 20 :size 1 :modified 0 :target \"a\")))",
            cx
        ),
        concat!(
            "(\"   -rw-r--r--  1 me staff   2 1970-01-01 00:00\" ",
            "\"drwxr-xr-x 12 0  staff 384 1970-01-01 00:00\" ",
            "\"  lrwxr-xr-x  1 me staff   1 1970-01-01 00:00 -> a\")"
        )
    );

    // Owners' names, from ls -lan and ls -la of the same directory.
    lisp("(set! dired-users nil) (set! dired-groups nil)", cx);
    lisp(
        r#"(dired-learn-from "total 8\n-rw-r--r--  1 501  20  2 Nov 15 10:22 a\n::med::\ntotal 8\n-rw-r--r--  1 me  staff  2 Nov 15 10:22 a\n")"#,
        cx,
    );
    assert_eq!(
        lisp("(list dired-users dired-groups)", cx),
        r#"(("501" "me") ("20" "staff"))"#
    );

    // The shell's command line, the names quoted.
    let script = |command: &str, cx: &mut VisualTestContext| {
        lisp(
            &format!("(dired-shell-script \"{command}\" (list \"a b\" \"it's\"))"),
            cx,
        )
    };
    assert_eq!(script("wc -l", cx), r#""wc -l 'a b' 'it'\\''s'""#);
    assert_eq!(
        script("tar czf x.tgz *", cx),
        r#""tar czf x.tgz 'a b' 'it'\\''s'""#
    );
    assert_eq!(
        script("gzip ? -k", cx),
        r#""gzip 'a b' -k; gzip 'it'\\''s' -k""#
    );

    assert_eq!(
        lisp("(dired-sort '(3 1 2 5 4) (fn (a b) (< a b)))", cx),
        "(1 2 3 4 5)"
    );
}

#[gpui::test]
fn programs_give_buffers_keys_of_their_own(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\ntwo\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let error = |source: &str, cx: &mut VisualTestContext| match cx
        .update(|_, cx| crate::script::eval(source, cx))
    {
        Ok(value) => panic!("{source}: {value}"),
        Err(error) => error.to_string(),
    };
    assert_eq!(lisp("(defkeys 'mine)", cx), "\"mine\"");
    // Run again, an init file defines it again.
    assert_eq!(lisp("(defkeys 'mine)", cx), "\"mine\"");
    assert!(error("(defkeys 'normal)", cx).contains("a table of keys already"));
    assert!(error("(defkeys 'a.b)", cx).contains("no name for a table"));
    assert!(
        error("(bind 'nope.insert \"x\" \"motion.down\")", cx)
            .contains("a table of defkeys (mine)")
    );

    lisp(
        r#"(do (bind 'mine "x" "motion.down")
               (bind 'mine.insert "<CR>" "insert.escape")
               (defcommand "user.mine" "Have my keys" (fn () (set-buffer-keys '(mine))))
               (defcommand "user.none" "Have none" (fn () (set-buffer-keys nil))))"#,
        cx,
    );
    assert_eq!(
        lisp(
            r#"(map (fn (next) (get next :command)) (bindings 'mine))"#,
            cx
        ),
        r#"("motion.down")"#
    );

    // Until the tab is in the table, x is vim's.
    cx.simulate_keystrokes("x");
    assert_eq!(text(&ws, cx), "ne\ntwo\n");
    cx.simulate_keystrokes(": u s e r . m i n e enter");
    cx.run_until_parked();
    cx.simulate_keystrokes("x");
    assert_eq!(cursor(&ws, cx), (2, 1));
    assert_eq!(text(&ws, cx), "ne\ntwo\n");
    cx.simulate_keystrokes("i enter");
    assert_eq!(mode(&ws, cx), Mode::Normal);
    assert!(lisp("(unbind 'mine \"x\")", cx) == "true");
    cx.simulate_keystrokes("x");
    assert_eq!(text(&ws, cx), "ne\nwo\n");

    cx.simulate_keystrokes(": u s e r . n o n e enter");
    cx.run_until_parked();
    cx.simulate_keystrokes("i enter escape");
    assert_eq!(text(&ws, cx), "ne\n\nwo\n");

    // A panel cannot take the name: its keys would go to the table.
    assert!(
        error("(defpanel 'mine (fn (panel) (col)))", cx).contains("a table of defkeys already")
    );

    // A program's tab written as a file is the program's no longer, keys
    // and all.
    lisp(
        r#"(do (bind 'mine "x" "motion.down")
               (defcommand "user.scratch" "A tab of mine"
                 (fn () (open-scratch "mine" "one\ntwo")
                        (set-buffer-keys '(mine))
                        (message (buffer-keys)))))"#,
        cx,
    );
    cx.simulate_keystrokes(": u s e r . s c r a t c h enter");
    cx.run_until_parked();
    assert_eq!(message(&ws, cx), r#"("mine")"#);
    cx.simulate_keystrokes("x");
    assert_eq!(cursor(&ws, cx), (2, 1));
    cx.simulate_keystrokes(": w space x . t x t enter");
    cx.run_until_parked();
    assert_eq!(project.read("x.txt"), "one\ntwo\n");
    cx.simulate_keystrokes("x");
    assert_eq!(text(&ws, cx), "one\nwo\n");
}

#[gpui::test]
fn programs_draw_the_status_and_title_bars(cx: &mut TestAppContext) {
    use crate::user_panel::At;
    let project = Project::new(&[("a.txt", "one\ntwo\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let eval = |source: &str, cx: &mut VisualTestContext| {
        let value = lisp(source, cx);
        cx.run_until_parked();
        value
    };
    let click = |x: f32, y: f32, cx: &mut VisualTestContext| {
        cx.simulate_click(point(px(x), px(y)), Modifiers::none());
        cx.run_until_parked();
    };
    let height = cx.update(|window, _| f32::from(window.viewport_size().height));
    let bar = |at: At, cx: &mut VisualTestContext| {
        let ws = workspace_id(cx);
        cx.update(|_, cx| {
            cx.global::<UserPanels>()
                .bar(at, ws)
                .map(|name| name.to_string())
        })
    };

    // A panel at 'status is up once defined, in place of the window's bar,
    // and told what that bar shows. Its click tells what it was drawn with.
    eval("(def seen nil)", cx);
    let layout = r#"(fn (panel)
        (row :width 'full :height 26
             :on-click (fn () (set! seen (list (get panel :mode) (get panel :line)
                                               (get panel :col) (get panel :path)
                                               (get panel :cmdline) (get panel :modified))))
          (text "bar")))"#;
    eval(&format!("(defpanel 'bar :at 'status {layout})"), cx);
    assert_eq!(bar(At::Status, cx), Some("bar".to_string()));
    click(50., height - 13., cx);
    assert_eq!(eval("seen", cx), r#"(normal 1 1 "a.txt" nil false)"#);
    // It is drawn again as the editor changes.
    cx.simulate_keystrokes("j l x");
    click(50., height - 13., cx);
    assert_eq!(eval("seen", cx), r#"(normal 2 2 "a.txt" nil true)"#);
    // The command line is the bar's to show while it is typed.
    cx.simulate_keystrokes(":");
    cx.simulate_input("ab");
    cx.run_until_parked();
    click(50., height - 13., cx);
    assert_eq!(eval("seen", cx), r#"(command 2 2 "a.txt" ":ab" true)"#);
    cx.simulate_keystrokes("escape");

    // A layout that fails gives way to the window's own bar, which says
    // why, until the panel has a layout again.
    eval("(set! seen nil)", cx);
    eval("(set-layout 'bar (fn (panel) (car 5)))", cx);
    assert_eq!(bar(At::Status, cx), None);
    let message = ws.read_with(cx, |ws, _| ws.message.clone().unwrap_or_default());
    assert!(message.starts_with("bar: "), "{message}");
    click(50., height - 13., cx);
    assert_eq!(eval("seen", cx), "nil");
    eval(&format!("(set-layout 'bar {layout})"), cx);
    click(50., height - 13., cx);
    assert_eq!(eval("(car seen)", cx), "normal");
    // Put away, the window's bar is back.
    eval("(hide-panel 'bar)", cx);
    assert_eq!(bar(At::Status, cx), None);
    eval("(set! seen nil)", cx);
    click(50., height - 13., cx);
    assert_eq!(eval("seen", cx), "nil");

    // A panel at 'title is drawn in the title bar, after the room the
    // window's buttons take.
    eval(
        r#"(defpanel 'top :at 'title
             (fn (panel)
               (row :width 'full :height 'full
                    :on-click (fn () (set! seen (get panel :title)))
                 (text "top"))))"#,
        cx,
    );
    assert_eq!(bar(At::Title, cx), Some("top".to_string()));
    click(300., TITLE / 2., cx);
    assert_eq!(eval("seen", cx), r#""a.txt — med""#);

    // The examples draw both bars without failing.
    for source in [STATUSLINE, TITLEBAR] {
        eval(&program(source), cx);
    }
    cx.simulate_keystrokes(":");
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(bar(At::Status, cx), Some("statusline".to_string()));
    assert_eq!(bar(At::Title, cx), Some("titlebar".to_string()));
}

#[gpui::test]
fn help_is_made_from_the_commands_and_their_keys(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n")]);
    let mine = r#"
        (defcommand "user.hello" "Say hello" (fn () nil))
        (bind 'normal "<Space>h" "user.hello")
        (defkeys 'listing)
        (bind 'listing.insert "<C-h>" "user.hello")
        (bind 'tree "H" "user.hello")
        (bind 'app "cmd-shift-h" "user.hello")
    "#;
    let (ws, cx) = open_with(&[TREE, mine], &project, &["a.txt"], cx);
    let title = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| ws.active_editor().unwrap().read(cx).title())
    };

    // A command by an ex name: what it says, its names, every key bound.
    cx.simulate_keystrokes(": h space w enter");
    cx.run_until_parked();
    assert_eq!(title(&ws, cx), crate::help::TAB);
    let page = text(&ws, cx);
    assert!(page.starts_with("workspace.save\nWrite the file"), "{page}");
    assert!(page.contains(":w  :write  :workspace.save"), "{page}");
    assert!(page.contains("normal  <Space>w"), "{page}");
    assert!(page.contains("app     cmd-s"), "{page}");
    assert_eq!(cursor(&ws, cx), (1, 1));

    // One of the init file's, in every kind of table; the same tab.
    cx.simulate_keystrokes("G : h e l p space : u s e r . h e l l o enter");
    cx.run_until_parked();
    let page = text(&ws, cx);
    assert!(page.starts_with("user.hello\nSay hello\n"), "{page}");
    for line in [
        "  normal          <Space>h",
        "  listing.insert  <C-h>",
        "  tree            H",
        "  app             cmd-shift-h",
    ] {
        assert!(page.contains(line), "{line:?} in\n{page}");
    }
    assert_eq!(cursor(&ws, cx), (1, 1));
    let tabs = ws.read_with(cx, |ws, _| ws.tabs().len());
    assert_eq!(tabs, 2);

    // The engine's commands have keys, and no command line.
    cx.simulate_keystrokes(": h space m o t i o n . w o r d _ f o r w a r d enter");
    cx.run_until_parked();
    let page = text(&ws, cx);
    assert!(page.contains("the command line cannot"), "{page}");
    assert!(!page.contains("Command line"), "{page}");
    assert!(page.contains("normal    w"), "{page}");

    // With nothing, every command.
    cx.simulate_keystrokes(": h enter");
    cx.run_until_parked();
    let page = text(&ws, cx);
    assert!(page.contains("\nuser.hello "), "{page}");
    assert!(page.contains("Say hello"), "{page}");
    assert!(page.contains("\nworkspace.help "), "{page}");
    let word = page
        .lines()
        .find(|line| line.starts_with("motion.word_forward "))
        .unwrap();
    assert!(word.ends_with(" w"), "{word}");

    // And what is no command says so, and leaves the page alone.
    cx.simulate_keystrokes(": h space n o p e enter");
    cx.run_until_parked();
    let said = ws.read_with(cx, |ws, _| ws.message.clone());
    assert_eq!(said.as_deref(), Some("No help for nope"));
    assert_eq!(text(&ws, cx), page);
}

/// Help says which file defined a command and bound its keys, and whose
/// it took the place of; what was typed is no one's to name.
#[gpui::test]
fn help_says_where_a_command_and_its_keys_came_from(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "one\n"),
        (
            "config/init.mlisp",
            "(load \"lib/one.mlisp\")\n(load \"lib/two.mlisp\")\n",
        ),
        (
            "config/lib/one.mlisp",
            "(defcommand \"user.hello\" \"Say hello\" (fn () nil))\n\
             (bind 'normal \"<space>h\" \"user.hello\")\n\
             (bind 'normal \"<Space>H\" \"user.hello\")\n\
             (set-option 'wrap true)\n",
        ),
        (
            "config/lib/two.mlisp",
            "(module two)\n\
             (defcommand \"user.hello\" \"Say hello again\" (fn () nil))\n\
             (bind 'normal \"<Space>h\" \"user.hello\")\n\
             (defpanel 'mine (fn (panel) (col)))\n\
             (add-hook 'opened (fn () nil))\n",
        ),
    ]);
    let (_ws, cx) = open_with(&[], &project, &["a.txt"], cx);
    let init = project.path("config/init.mlisp");
    cx.update(|_, cx| {
        assert!(crate::script::run_init(&init, cx));
        assert_eq!(crate::script::take_message(cx), None);
        crate::script::eval(r#"(bind 'normal "<Space>x" "user.hello")"#, cx).unwrap();
    });
    let file = |name: &str| crate::workspace::tilde(&project.path(name).display().to_string());
    let one = file("config/lib/one.mlisp");
    let two = format!("{} (module two)", file("config/lib/two.mlisp"));
    let page = cx.update(|_, cx| crate::help::page("user.hello", cx).unwrap());
    assert!(
        page.starts_with(&format!(
            "user.hello\nSay hello again\nDefined in {two}, over {one}\n"
        )),
        "{page}"
    );
    for line in [
        format!("  normal  <Space>H  bound in {one}\n"),
        format!("  normal  <Space>h  bound in {two}, over {one}\n"),
        "  normal  <Space>x\n".to_string(),
    ] {
        assert!(page.contains(&line), "{line:?} in\n{page}");
    }

    // Panels, hooks and options are known by who did them too, and none
    // of it once the init file runs again.
    use crate::script::{Thing, owners};
    let who = |thing: Thing, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            owners(&thing, cx)
                .iter()
                .filter_map(|source| source.describe())
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(who(Thing::Panel("mine".into()), cx), [two.as_str()]);
    assert_eq!(who(Thing::Hook("opened".into()), cx), [two.as_str()]);
    assert_eq!(who(Thing::Option("wrap".into()), cx), [one.as_str()]);
    cx.update(|_, cx| crate::script::run_init(&project.path("config/nope.mlisp"), cx));
    assert_eq!(who(Thing::Panel("mine".into()), cx), Vec::<String>::new());
}

#[gpui::test]
fn help_works_with_no_keys_bound(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n")]);
    let (ws, cx) = open_window(false, &[], &project, &["a.txt"], cx);
    cx.simulate_keystrokes(": h e l p space w q enter");
    cx.run_until_parked();
    let page = text(&ws, cx);
    assert!(page.starts_with("workspace.save_and_quit\n"), "{page}");
    assert!(
        page.contains(":x  :wq  :xit  :workspace.save_and_quit"),
        "{page}"
    );
    assert!(
        page.contains("  none: (bind 'normal \"<keys>\" \"workspace.save_and_quit\")"),
        "{page}"
    );
}

#[gpui::test]
fn the_registers_are_listed_in_a_tab(cx: &mut TestAppContext) {
    let project = Project::new(&[("src/a.txt", "one two\nthree\n")]);
    let (ws, cx) = open_with(&[], &project, &["src/a.txt"], cx);
    let title = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| ws.active_editor().unwrap().read(cx).title())
    };
    let cmdline = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            let editor = ws.active_editor().unwrap().read(cx);
            editor.vim.cmdline().map(|(_, text)| text.to_string())
        })
    };

    // A yank by name, a deleted line, and in insert mode the file's
    // path, which is the one from the project's root.
    cx.simulate_keystrokes("\" a y i w j d d shift-o ctrl-r");
    cx.simulate_input("%");
    cx.simulate_keystrokes("escape");
    assert_eq!(text(&ws, cx), "src/a.txt\none two\n");

    // The command line takes a register too, and the word under the cursor.
    cx.simulate_keystrokes(": ctrl-r a");
    assert_eq!(cmdline(&ws, cx).as_deref(), Some("one"));
    cx.simulate_keystrokes("ctrl-r ctrl-w");
    assert_eq!(cmdline(&ws, cx).as_deref(), Some("onetxt"));
    cx.simulate_keystrokes("escape");

    cx.simulate_keystrokes(": r e g enter");
    cx.run_until_parked();
    assert_eq!(title(&ws, cx), crate::workspace::REGISTERS_TAB);
    let page = [
        "\"\"   three^J",
        "\"0   one",
        "\"1   three^J",
        "\"a   one",
        "\".   src/a.txt",
        "\":   reg",
        "\"%   src/a.txt",
        "",
    ];
    assert_eq!(text(&ws, cx), page.join("\n"));
    assert_eq!(cursor(&ws, cx), (1, 1));

    // By name, in the same tab; the tab has no file, so no `%`.
    cx.simulate_keystrokes(": d i space a 1 % enter");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "\"1   three^J\n\"a   one\n");
    assert_eq!(ws.read_with(cx, |ws, _| ws.tabs().len()), 2);
    cx.simulate_keystrokes(": r e g space z enter");
    cx.run_until_parked();
    assert_eq!(message(&ws, cx), "Those registers hold no text");
}

#[gpui::test]
fn the_keys_of_insert_mode_reach_the_engine(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one two\n")]);
    let (ws, cx) = open_with(&[], &project, &["a.txt"], cx);

    // The name of the register is a key for the engine. Any other
    // letter typed in insert mode or on the command line is text, which
    // is left for the input method to compose with.
    let key = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            let editor = ws.active_editor().unwrap().read(cx);
            editor.key_of(&gpui::Keystroke::parse("a").unwrap())
        })
    };
    assert_eq!(key(&ws, cx), Some(med_vim::Key::Char('a')));
    cx.simulate_keystrokes("i");
    assert_eq!(key(&ws, cx), None);
    cx.simulate_keystrokes("ctrl-r");
    assert_eq!(key(&ws, cx), Some(med_vim::Key::Char('a')));
    cx.simulate_keystrokes("a");
    assert_eq!(key(&ws, cx), None);
    cx.simulate_keystrokes("escape :");
    assert_eq!(key(&ws, cx), None);
    cx.simulate_keystrokes("ctrl-r");
    assert_eq!(key(&ws, cx), Some(med_vim::Key::Char('a')));
    cx.simulate_keystrokes("a escape");

    // ctrl-o: one normal mode command, and insert mode again.
    cx.simulate_keystrokes("i ctrl-o");
    assert_eq!(mode(&ws, cx), Mode::Normal);
    cx.simulate_keystrokes("d w");
    assert_eq!(mode(&ws, cx), Mode::Insert);
    cx.simulate_input("2 ");
    assert_eq!(text(&ws, cx), "2 two\n");
    // ctrl-v: the key as it is; ctrl-r: a register.
    cx.simulate_keystrokes("ctrl-v tab ctrl-r");
    cx.simulate_input("-");
    cx.simulate_keystrokes("escape");
    assert_eq!(text(&ws, cx), "2 \tone two\n");
    // One step to undo.
    cx.simulate_keystrokes("u");
    assert_eq!(text(&ws, cx), "one two\n");

    // Back to where the text was last changed. (`gi` is the engine's
    // too, but the example keys give it to the language server.)
    cx.simulate_keystrokes("$ i");
    cx.simulate_input("x");
    cx.simulate_keystrokes("escape 0 g ;");
    assert_eq!(text(&ws, cx), "one twxo\n");
    assert_eq!(cursor(&ws, cx), (1, 7));
}

#[gpui::test]
fn replace_mode_is_a_mode_of_its_own(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one two\n3\n")]);
    let hooks = r#"
        (def modes nil) (def seen nil)
        (add-hook 'mode-changed (fn (mode) (set! modes (cons mode modes))))
        (defcommand "user.look" "Note the mode" (fn () (set! seen (mode))))
        (bind 'insert "<C-g>" "user.look")"#;
    let (ws, cx) = open_with(&[hooks], &project, &["a.txt"], cx);
    lisp("(set! modes nil)", cx);

    cx.simulate_keystrokes("R");
    cx.run_until_parked();
    assert_eq!(mode(&ws, cx), Mode::Replace);
    // Asked from a key of the insert table, which is its table too.
    cx.simulate_keystrokes("ctrl-g");
    cx.run_until_parked();
    assert_eq!(lisp("seen", cx), "replace");
    assert_eq!(lisp("modes", cx), "(replace)");
    // What is typed goes over the text; backspace puts it back.
    cx.simulate_input("ab");
    cx.simulate_input("c");
    cx.simulate_keystrokes("backspace");
    assert_eq!(text(&ws, cx), "abe two\n3\n");
    // The keys of insert mode are its keys.
    cx.simulate_keystrokes("ctrl-o");
    assert_eq!(mode(&ws, cx), Mode::Normal);
    cx.simulate_keystrokes("$");
    assert_eq!(mode(&ws, cx), Mode::Replace);
    cx.simulate_input("!");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "abe tw!\n3\n");
    assert_eq!(mode(&ws, cx), Mode::Normal);
    assert_eq!(lisp("(first modes)", cx), "normal");
    cx.simulate_keystrokes("u");
    assert_eq!(text(&ws, cx), "one two\n3\n");

    // A number goes up, and the last `:s` runs again.
    cx.simulate_keystrokes("j ctrl-a");
    assert_eq!(text(&ws, cx), "one two\n4\n");
    cx.simulate_keystrokes(": s / 4 / o space o / enter : 1 s / o / 0 / enter j &");
    assert_eq!(text(&ws, cx), "0ne two\n0 o\n");
}

#[gpui::test]
fn the_engines_ex_commands_run_from_the_command_line(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "c x\nb\na x\n")]);
    let (ws, cx) = open_with(&[], &project, &["a.txt"], cx);

    let ex = |line: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(":");
        cx.simulate_input(line);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
    };
    ex("sort", cx);
    assert_eq!(text(&ws, cx), "a x\nb\nc x\n");
    ex("g/x/norm A!", cx);
    assert_eq!(text(&ws, cx), "a x!\nb\nc x!\n");
    assert_eq!(mode(&ws, cx), Mode::Normal);
    ex("1m $", cx);
    assert_eq!(text(&ws, cx), "b\nc x!\na x!\n");
    ex("v/x/t.", cx);
    assert_eq!(text(&ws, cx), "b\nb\nc x!\na x!\n");
    // Each was one step to undo.
    cx.simulate_keystrokes("u u u u");
    assert_eq!(text(&ws, cx), "c x\nb\na x\n");
    // A name the engine does not know is still the host's to say so.
    ex("sortx", cx);
    assert_eq!(message(&ws, cx), "Not an editor command: sortx");
}

#[gpui::test]
fn text_width_is_how_wide_gq_leaves_lines(cx: &mut TestAppContext) {
    let words = |count: usize| vec!["word"; count].join(" ");
    let long = words(30);
    let project = Project::new(&[
        ("a.txt", &format!("{long}\n\n{long}\n")),
        ("b.rs", &format!("    // {long}\nfn main() {{}}\n")),
    ]);
    let (ws, cx) = open_with(&[], &project, &["a.txt"], cx);
    let widths = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| -> Vec<usize> {
        text(ws, cx)
            .lines()
            .map(|line| line.chars().count())
            .collect()
    };

    // 80 cells to a line: 16 words and the spaces between them are 79.
    cx.simulate_keystrokes("g q i p");
    assert_eq!(widths(&ws, cx), [79, 69, 0, 149]);
    assert_eq!(cursor(&ws, cx), (2, 1));
    cx.simulate_keystrokes("u");
    assert_eq!(widths(&ws, cx), [149, 0, 149]);

    // This tab's own.
    eval_in(&ws, "(set-buffer-option 'text-width 40)", cx);
    cx.simulate_keystrokes("g g g q i p");
    assert_eq!(widths(&ws, cx), [39, 39, 39, 29, 0, 149]);
    cx.simulate_keystrokes("u");
    // Every tab's, which this tab goes by again once its own is reset.
    assert_eq!(lisp("(set-option 'text-width 20)", cx), "nil");
    cx.simulate_keystrokes("g g g w w");
    assert_eq!(widths(&ws, cx)[..2], [39, 39]);
    cx.simulate_keystrokes("u");
    eval_in(&ws, "(reset-buffer-option 'text-width)", cx);
    cx.simulate_keystrokes("g g g w w");
    assert_eq!(widths(&ws, cx)[..2], [19, 19]);
    assert_eq!(cursor(&ws, cx), (1, 1));
    cx.simulate_keystrokes("u");

    // A comment: each line starts as the first did.
    ws.update_in(cx, |ws, window, cx| {
        ws.open_path(&project.path("b.rs"), window, cx);
    });
    cx.simulate_keystrokes("g q q");
    let text = text(&ws, cx);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "    // word word");
    assert_eq!(lines.len(), 16);
    assert!(lines[..15].iter().all(|line| line.starts_with("    // ")));
    assert_eq!(lines[15], "fn main() {}");

    for bad in ["0", "1001", "true", "nil"] {
        let source = format!("(set-option 'text-width {bad})");
        assert!(
            cx.update(|_, cx| crate::script::eval(&source, cx)).is_err(),
            "{bad}"
        );
    }
}

#[gpui::test]
fn programs_define_operators(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one two\nthree\n\nfour\n")]);
    let program = r#"
        (def seen nil)
        (defoperator "user.note" "Note the text it is given"
          (fn (start end kind)
            (set! seen (list start end kind (buffer-text start end)))))
        (defoperator "user.mark" "Put a mark in place of the text"
          (fn (start end kind) (edit start end "X")))
        (defoperator "user.sort" "Sort the lines of the text"
          (fn (start end kind)
            (feed-keys (str ":" (nth 0 start) "," (nth 0 end) "sort<CR>"))))
        (bind '(normal visual operator) "gs" "user.note")
        (bind '(normal visual operator) "gm" "user.mark")
        (bind '(normal visual operator) "gz" "user.sort")
        (defcommand "user.cmd" "Note how it was run"
          (fn () (set! seen (list command-range command-arg))))"#;
    let (ws, cx) = open_with(&[program], &project, &["a.txt"], cx);
    let keys = |keys: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
    };

    // A text object: where it starts, where it ends, and that it is
    // characters. The cursor is at its start, the text as it was.
    keys("w l g s i w", cx);
    assert_eq!(lisp("seen", cx), r#"((1 5) (1 8) chars "two")"#);
    assert_eq!(cursor(&ws, cx), (1, 5));
    // The key twice: the line. A paragraph: its lines.
    keys("g s s", cx);
    assert_eq!(lisp("seen", cx), r#"((1 1) (1 8) lines "one two")"#);
    keys("g s i p", cx);
    assert_eq!(lisp("seen", cx), r#"((1 1) (2 6) lines "one two\nthree")"#);
    // What is selected.
    keys("v l g s", cx);
    assert_eq!(lisp("seen", cx), r#"((1 1) (1 3) chars "on")"#);
    assert_eq!(mode(&ws, cx), Mode::Normal);
    keys("j shift-v g s", cx);
    assert_eq!(lisp("seen", cx), r#"((2 1) (2 6) lines "three")"#);
    assert_eq!(text(&ws, cx), "one two\nthree\n\nfour\n");

    // What the function changes is a step to undo, and `.` gives the
    // operator the same again from where the cursor is.
    keys("g g g m i w", cx);
    assert_eq!(text(&ws, cx), "X two\nthree\n\nfour\n");
    keys("j .", cx);
    assert_eq!(text(&ws, cx), "X two\nX\n\nfour\n");
    keys("u u", cx);
    assert_eq!(text(&ws, cx), "one two\nthree\n\nfour\n");

    // It can type an ex command with the lines.
    keys("g g g z shift-g", cx);
    assert_eq!(text(&ws, cx), "\nfour\none two\nthree\n");
    keys("u", cx);
    assert_eq!(text(&ws, cx), "one two\nthree\n\nfour\n");

    // An operator is not a command to run.
    assert_eq!(
        run_line(&ws, "user.note", cx),
        "user.note is an operator: bind it to a key"
    );
    let failed = cx
        .update(|_, cx| crate::script::eval(r#"(run "user.note")"#, cx))
        .unwrap_err()
        .to_string();
    assert!(failed.contains("user.note is an operator"), "{failed}");
    let taken = cx
        .update(|_, cx| {
            let again = r#"(defcommand "user.note" "Again" (fn () nil))"#;
            crate::script::eval(again, cx)
        })
        .unwrap_err()
        .to_string();
    assert!(taken.contains("one of the editor's own"), "{taken}");

    // The lines an ex command was given before its name.
    let ex = |line: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(":");
        cx.simulate_input(line);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
    };
    ex("2,4user.cmd now", cx);
    assert_eq!(lisp("seen", cx), r#"((2 4) "now")"#);
    ex("user.cmd", cx);
    assert_eq!(lisp("seen", cx), r#"(nil "")"#);
    ex("%user.cmd", cx);
    assert_eq!(lisp("seen", cx), r#"((1 4) "")"#);

    // The init file run again: the operators are forgotten, and their
    // keys with them.
    cx.update(|_, cx| {
        crate::script::run_init(&project.path("config/nope.mlisp"), cx);
        bind_example_keys(cx);
    });
    keys("g g g m e", cx);
    assert_eq!(text(&ws, cx), "one two\nthree\n\nfour\n");
    assert_eq!(mode(&ws, cx), Mode::Normal);
    let gone = cx
        .update(|_, cx| {
            let bind = r#"(bind 'normal "gm" "user.mark")"#;
            crate::script::eval(bind, cx)
        })
        .unwrap_err()
        .to_string();
    assert!(gone.contains("there is no command user.mark"), "{gone}");
}

#[gpui::test]
fn lines_go_through_a_command_and_come_from_one(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "c\nb\na\n"), ("other.txt", "x\ny\n")]);
    let (ws, cx) = open_with(&[], &project, &["a.txt"], cx);
    let ex = |line: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(":");
        cx.simulate_input(line);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
    };
    let said = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| message(ws, cx);

    // The whole file through a command, as one step to undo.
    ex("%!sort", cx);
    assert!(
        wait_for(cx, |cx| text(&ws, cx) == "a\nb\nc\n"),
        "{} / {}",
        text(&ws, cx),
        said(&ws, cx)
    );
    assert_eq!(said(&ws, cx), "3 lines from sort");
    assert_eq!(cursor(&ws, cx), (1, 1));
    cx.simulate_keystrokes("u");
    assert_eq!(text(&ws, cx), "c\nb\na\n");
    // Some lines; the command reads them and prints others.
    ex("2,3!tr a-z A-Z; echo more", cx);
    assert!(wait_for(cx, |cx| text(&ws, cx) == "c\nB\nA\nmore\n"));
    assert_eq!(cursor(&ws, cx), (2, 1));
    cx.simulate_keystrokes("u");
    // The `!` operator opens the command line on the lines.
    cx.simulate_keystrokes("g g ! j");
    cx.simulate_input("sort");
    cx.simulate_keystrokes("enter");
    assert!(wait_for(cx, |cx| text(&ws, cx) == "b\nc\na\n"));
    cx.simulate_keystrokes("u");
    // A command that fails changes nothing, and says what was wrong.
    ex("%!echo no; echo broken >&2; exit 2", cx);
    assert!(wait_for(cx, |cx| said(&ws, cx).contains("broken")));
    assert_eq!(said(&ws, cx), "echo no; echo broken >&2; exit 2: broken");
    ex("%!exit 3", cx);
    assert!(wait_for(cx, |cx| said(&ws, cx) == "exit 3: exit 3"));
    assert_eq!(text(&ws, cx), "c\nb\na\n");
    // A command that prints nothing takes the lines away.
    ex("1,2!cat >/dev/null", cx);
    assert!(wait_for(cx, |cx| text(&ws, cx) == "a\n"));
    cx.simulate_keystrokes("u");
    assert_eq!(text(&ws, cx), "c\nb\na\n");

    // A file's text below the cursor's line, or below a line.
    cx.simulate_keystrokes("g g");
    ex("r other.txt", cx);
    assert_eq!(text(&ws, cx), "c\nx\ny\nb\na\n");
    assert_eq!(cursor(&ws, cx), (2, 1));
    assert_eq!(said(&ws, cx), "2 lines from other.txt");
    cx.simulate_keystrokes("u");
    assert_eq!(text(&ws, cx), "c\nb\na\n");
    ex("$read other.txt", cx);
    assert_eq!(text(&ws, cx), "c\nb\na\nx\ny\n");
    cx.simulate_keystrokes("u");
    // What a command prints.
    ex("2r !echo hi; echo there", cx);
    assert!(wait_for(cx, |cx| text(&ws, cx) == "c\nb\nhi\nthere\na\n"));
    assert_eq!(cursor(&ws, cx), (3, 1));
    cx.simulate_keystrokes("u");
    assert_eq!(text(&ws, cx), "c\nb\na\n");
    // Nothing to read, and a command that fails.
    ex("r", cx);
    assert!(
        said(&ws, cx).starts_with("Give :r a file"),
        "{}",
        said(&ws, cx)
    );
    ex("r nowhere.txt", cx);
    assert!(
        said(&ws, cx).starts_with("nowhere.txt: "),
        "{}",
        said(&ws, cx)
    );
    ex("r !echo bad >&2; exit 1", cx);
    assert!(wait_for(cx, |cx| said(&ws, cx).ends_with(": bad")));
    assert_eq!(text(&ws, cx), "c\nb\na\n");

    // A range for a command that uses none: it runs as it would.
    ex("1,2w", cx);
    assert!(!dirty(&ws, cx));
    // The file is not one a server formats.
    let none = "No language server formats a part of a file";
    ex("1,2format", cx);
    assert_eq!(said(&ws, cx), none);
    ex("w", cx);
    cx.simulate_keystrokes("= =");
    cx.run_until_parked();
    assert_eq!(said(&ws, cx), none);

    // With no range, `:!` shows what is printed in a tab, as before.
    ex("!echo hi", cx);
    assert!(wait_for(cx, |cx| said(&ws, cx) == ":!echo hi: exit 0"));
    assert_eq!(tab_titles(&ws, cx), ["a.txt", "shell output"]);
    cx.simulate_keystrokes("g T");
    assert_eq!(text(&ws, cx), "c\nb\na\n");
}

#[gpui::test]
fn a_listing_runs_every_command(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        ("b.txt", "b\n"),
        ("c.tar.gz", "not really\n"),
        ("d.gz.txt", "d\n"),
        ("run.sh", "echo\n"),
        ("sub/inner.txt", "inner\n"),
        ("sub2/x", "x\n"),
    ]);
    let (ws, cx) = open_with(&[DIRED], &project, &["a.txt"], cx);
    let dir = format!("\"{}\"", project.0.display());
    let marked =
        |cx: &mut VisualTestContext| lisp(&format!("(dired-names (dired-marked {dir} \"*\"))"), cx);
    let answer = |typed: &str, cx: &mut VisualTestContext| {
        cx.run_until_parked();
        assert!(shown("dired-prompt", cx));
        cx.simulate_input(typed);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
    };
    let line_of = |name: &str, cx: &mut VisualTestContext| {
        lisp(&format!("(dired-line-of {dir} \"{name}\")"), cx)
    };
    let to = |name: &str, cx: &mut VisualTestContext| {
        let line = line_of(name, cx);
        cx.simulate_keystrokes(&format!("{line} shift-g"));
    };
    cx.simulate_keystrokes("space -");
    cx.run_until_parked();
    assert_eq!(
        text(&ws, cx),
        "sub/\nsub2/\na.txt\nb.txt\nc.tar.gz\nd.gz.txt\nrun.sh\n"
    );

    // > and < go from directory to directory.
    cx.simulate_keystrokes("g g >");
    assert_eq!(cursor(&ws, cx), (2, 1));
    cx.simulate_keystrokes(">");
    assert_eq!(message(&ws, cx), "No more directories");
    cx.simulate_keystrokes("<");
    assert_eq!(cursor(&ws, cx), (1, 1));

    // * . marks by an extension, dots and all.
    cx.simulate_keystrokes("* .");
    answer("tar.gz", cx);
    assert_eq!(marked(cx), r#"("c.tar.gz")"#);
    cx.simulate_keystrokes("U * .");
    answer(".txt", cx);
    assert_eq!(marked(cx), r#"("a.txt" "b.txt" "d.gz.txt")"#);

    // % R and % C ask twice: the expression, then its replacement.
    cx.simulate_keystrokes("U");
    to("a.txt", cx);
    cx.simulate_keystrokes("m m % R");
    answer("\\.txt$", cx);
    answer(".md", cx);
    assert_eq!(message(&ws, cx), "renamed 2");
    assert_eq!(project.read("a.md"), "a\n");
    assert_eq!(project.read("b.md"), "b\n");
    assert_eq!(marked(cx), "nil");
    to("a.md", cx);
    cx.simulate_keystrokes("% C");
    answer("^a", cx);
    answer("copy-of-a", cx);
    assert!(wait_for(cx, |_| project.path("copy-of-a.md").exists()));

    // M with a mode chmod knows by letters, T and Z run programs.
    to("run.sh", cx);
    cx.simulate_keystrokes("M");
    answer("u+x", cx);
    assert!(wait_for(cx, |cx| message(&ws, cx) == "changed 1"));
    let mode = lisp(
        &format!(
            "(get (file-info \"{}\") :mode)",
            project.path("run.sh").display()
        ),
        cx,
    );
    assert_eq!(mode.parse::<u32>().unwrap() & 0o100, 0o100);
    cx.simulate_keystrokes("T");
    assert!(wait_for(cx, |cx| message(&ws, cx) == "touched 1"));
    to("d.gz.txt", cx);
    cx.simulate_keystrokes("Z");
    assert!(wait_for(cx, |cx| message(&ws, cx) == "compressed 1"));
    assert!(project.path("d.gz.txt.gz").exists());
    to("d.gz.txt.gz", cx);
    cx.simulate_keystrokes("Z");
    assert!(wait_for(cx, |cx| message(&ws, cx) == "compressed 1"));
    assert_eq!(project.read("d.gz.txt"), "d\n");

    // = diffs the file with another, in a tab of its own.
    to("b.md", cx);
    cx.simulate_keystrokes("=");
    answer("a.md", cx);
    assert!(wait_for(cx, |cx| tab_titles(&ws, cx).contains(&"*diff*".to_string())));
    assert!(text(&ws, cx).contains("-a\n+b\n"), "{}", text(&ws, cx));
    cx.simulate_keystrokes("space -");
    cx.run_until_parked();

    // s lists the newest first, and back; ( hides the details.
    let order =
        |cx: &mut VisualTestContext| lisp(&format!("(dired-names (dired-get {dir} :entries))"), cx);
    let by_name = order(cx);
    cx.simulate_keystrokes("s");
    assert_eq!(message(&ws, cx), "Newest first");
    assert_eq!(lisp(&format!("(dired-get {dir} :sort)"), cx), "time");
    cx.simulate_keystrokes("s");
    assert_eq!(order(cx), by_name);
    let lines = decoration_lines(&ws, "dired", cx).len();
    cx.simulate_keystrokes("(");
    assert!(decoration_lines(&ws, "dired", cx).len() < lines);
    cx.simulate_keystrokes("(");
    assert_eq!(decoration_lines(&ws, "dired", cx).len(), lines);

    // g r reads what changed behind the listing's back.
    std::fs::write(project.path("new.txt"), "n\n").unwrap();
    cx.simulate_keystrokes("g r");
    cx.run_until_parked();
    assert!(text(&ws, cx).contains("new.txt\n"));

    // q closes it.
    cx.simulate_keystrokes("q");
    cx.run_until_parked();
    assert!(!tab_titles(&ws, cx).iter().any(|title| title.ends_with('/')));
}

#[gpui::test]
fn the_command_line_lists_its_matches(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n"), ("src/main.rs", "\n"), ("sub/x.txt", "\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let menu = |cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            let editor = ws.active_editor().unwrap().read(cx);
            editor
                .cmdline_matches()
                .map(|(matches, selected)| (matches.to_vec(), selected))
        })
    };
    let listed =
        |selected: Option<usize>| Some((vec!["src/".to_string(), "sub/".to_string()], selected));

    // None before `Tab`, then all of them, the one on the line marked.
    cx.simulate_keystrokes(":");
    cx.simulate_input("e s");
    assert_eq!(menu(cx), None);
    cx.simulate_keystrokes("tab");
    assert_eq!(menu(cx), listed(Some(0)));
    cx.simulate_keystrokes("tab");
    assert_eq!(menu(cx), listed(Some(1)));
    // Back to what was typed: still there, none marked.
    cx.simulate_keystrokes("tab");
    assert_eq!(menu(cx), listed(None));

    // Typing on, or leaving the line, puts it away.
    cx.simulate_keystrokes("tab");
    cx.simulate_input("x");
    assert_eq!(menu(cx), None);
    cx.simulate_keystrokes("escape :");
    cx.simulate_input("e s");
    cx.simulate_keystrokes("tab escape");
    assert_eq!(menu(cx), None);

    // One match goes on the line; there is nothing to choose from.
    cx.simulate_keystrokes(":");
    cx.simulate_input("wr");
    cx.simulate_keystrokes("tab");
    assert_eq!(menu(cx), None);

    // The menu is under the word it completes, wherever the bar has the
    // line: the same for each match, further right past `e `.
    let word_x = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        ws.read_with(cx, |ws, cx| {
            ws.active_editor().unwrap().read(cx).cmdline_word_x()
        })
    };
    cx.simulate_keystrokes("escape :");
    cx.simulate_input("q");
    cx.simulate_keystrokes("tab");
    // Within the rounding of the bar's layout.
    let near = |a: gpui::Pixels, b: gpui::Pixels| (a - b).abs() < px(1.);
    let name = word_x(cx).expect("the bar has a caret");
    cx.simulate_keystrokes("tab");
    assert!(near(word_x(cx).unwrap(), name));
    cx.simulate_keystrokes("escape :");
    cx.simulate_input("e s");
    cx.simulate_keystrokes("tab");
    let file = word_x(cx).expect("the bar has a caret");
    assert!(file > name, "{file:?} past {name:?}");
    cx.simulate_keystrokes("tab");
    assert!(near(word_x(cx).unwrap(), file));
}

#[gpui::test]
fn tab_completes_the_command_line(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        ("src/main.rs", "fn main() {}\n"),
        ("src/menu.rs", "\n"),
        ("sub/x.txt", "\n"),
        ("my notes/n.txt", "\n"),
        (".hidden", "\n"),
    ]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let line = |cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            let editor = ws.active_editor().unwrap().read(cx);
            editor
                .vim
                .cmdline()
                .map(|(kind, text)| format!("{kind}{text}"))
        })
    };
    let typed = |text: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes("escape :");
        cx.simulate_input(text);
    };

    // Command names: one match is all there is.
    typed("wr", cx);
    cx.simulate_keystrokes("tab");
    assert_eq!(line(cx).as_deref(), Some(":write"));

    // Several: each `Tab` the next, then back to what was typed;
    // `S-Tab` the other way.
    typed("q", cx);
    cx.simulate_keystrokes("tab");
    assert_eq!(line(cx).as_deref(), Some(":q"));
    cx.simulate_keystrokes("tab");
    assert_eq!(line(cx).as_deref(), Some(":qa"));
    cx.simulate_keystrokes("shift-tab shift-tab");
    assert_eq!(line(cx).as_deref(), Some(":q"));
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(line(cx).as_deref(), Some(":quit"));

    // Typing in between starts again from what is there now.
    typed("q", cx);
    cx.simulate_keystrokes("tab tab");
    cx.simulate_input("l");
    assert_eq!(line(cx).as_deref(), Some(":qal"));
    cx.simulate_keystrokes("tab");
    assert_eq!(line(cx).as_deref(), Some(":qall"));

    // A new command line starts afresh, though it reads like the last
    // one did.
    typed("e s", cx);
    cx.simulate_keystrokes("tab");
    assert_eq!(line(cx).as_deref(), Some(":e src/"));
    typed("e src/", cx);
    cx.simulate_keystrokes("tab");
    assert_eq!(line(cx).as_deref(), Some(":e src/main.rs"));

    // The engine's own commands, after a range.
    typed("%nohls", cx);
    cx.simulate_keystrokes("tab");
    assert_eq!(line(cx).as_deref(), Some(":%nohlsearch"));

    // Files, from the project's root; into a directory with the next `Tab`;
    // no dot files unless asked for.
    typed("e s", cx);
    cx.simulate_keystrokes("tab");
    assert_eq!(line(cx).as_deref(), Some(":e src/"));
    cx.simulate_keystrokes("tab");
    assert_eq!(line(cx).as_deref(), Some(":e sub/"));
    cx.simulate_keystrokes("tab");
    assert_eq!(line(cx).as_deref(), Some(":e s"));
    typed("e src/", cx);
    cx.simulate_keystrokes("tab");
    assert_eq!(line(cx).as_deref(), Some(":e src/main.rs"));
    typed("w! ", cx);
    cx.simulate_keystrokes("tab");
    assert_eq!(line(cx).as_deref(), Some(":w! a.txt"));
    typed("e .h", cx);
    cx.simulate_keystrokes("tab");
    assert_eq!(line(cx).as_deref(), Some(":e .hidden"));
    typed("e my n", cx);
    cx.simulate_keystrokes("tab");
    assert_eq!(line(cx).as_deref(), Some(":e my notes/"));
    let absolute = format!("e {}/sub/", project.0.display());
    typed(&absolute, cx);
    cx.simulate_keystrokes("tab");
    assert_eq!(line(cx), Some(format!(":{absolute}x.txt")));

    // Help topics are commands, the engine's too.
    typed("h motion.word_f", cx);
    cx.simulate_keystrokes("tab");
    assert_eq!(line(cx).as_deref(), Some(":h motion.word_forward"));

    // Nothing to complete, or an argument nothing completes: no change,
    // and no tab typed.
    for text in ["zzz", "rename fo", "e nothing/"] {
        typed(text, cx);
        cx.simulate_keystrokes("tab");
        assert_eq!(line(cx), Some(format!(":{text}")));
    }

    // A search is not completed.
    cx.simulate_keystrokes("escape /");
    cx.simulate_input("fo");
    cx.simulate_keystrokes("tab");
    assert_eq!(line(cx).as_deref(), Some("/fo\t"));

    // And what was completed runs.
    cx.simulate_keystrokes("escape");
    typed("e sub/", cx);
    cx.simulate_keystrokes("tab enter");
    cx.run_until_parked();
    assert_eq!(active_file(&ws, cx), Some(project.path("sub/x.txt")));
}

/// What the panes show, from the top left: each's file name or scratch
/// name ("" for an empty tab), the focused one with a * after it.
fn panes(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    workspace.read_with(cx, |ws, cx| {
        let infos = ws.pane_infos(cx);
        infos
            .into_iter()
            .map(|info| {
                let name = match (info.scratch, info.path) {
                    (Some(name), _) => name.to_string(),
                    (None, Some(path)) => path.file_name().unwrap().to_string_lossy().into_owned(),
                    (None, None) => String::new(),
                };
                format!("{name}{}", if info.focused { "*" } else { "" })
            })
            .collect()
    })
}

/// Evaluate Lisp for the workspace, as `:eval` does, and give what it
/// comes to.
fn eval_here(workspace: &Entity<Workspace>, source: &str, cx: &mut VisualTestContext) -> String {
    let source = source.to_string();
    workspace.update_in(cx, |_, window, cx| {
        crate::script::eval_from(source, window, cx)
    });
    cx.run_until_parked();
    message(workspace, cx)
}

#[gpui::test]
fn splits_into_panes_and_moves_between_them(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n"), ("b.txt", "two\n")]);
    let (ws, cx) = open(&project, &["a.txt", "b.txt"], cx);
    assert_eq!(panes(&ws, cx), ["a.txt*"]);

    // A new pane, to the right, with an empty tab and the keys.
    cx.simulate_keystrokes("ctrl-w v");
    assert_eq!(panes(&ws, cx), ["a.txt", "*"]);
    assert_eq!(active_file(&ws, cx), None);

    // A file open in another pane comes over: one buffer to a file. The
    // pane it left shows the tab it has left.
    cx.simulate_keystrokes(": e space a . t x t enter");
    assert_eq!(panes(&ws, cx), ["b.txt", "a.txt*"]);
    assert_eq!(tab_titles(&ws, cx), ["a.txt"]);

    // Below the right one, then about by direction: across the column,
    // in at its top.
    cx.simulate_keystrokes("ctrl-w s");
    assert_eq!(panes(&ws, cx), ["b.txt", "a.txt", "*"]);
    cx.simulate_keystrokes("ctrl-w k");
    assert_eq!(panes(&ws, cx), ["b.txt", "a.txt*", ""]);
    cx.simulate_keystrokes("ctrl-w h");
    assert_eq!(panes(&ws, cx), ["b.txt*", "a.txt", ""]);
    cx.simulate_keystrokes("ctrl-w h");
    assert_eq!(panes(&ws, cx), ["b.txt*", "a.txt", ""]);
    cx.simulate_keystrokes("ctrl-w l ctrl-w j");
    assert_eq!(panes(&ws, cx), ["b.txt", "a.txt", "*"]);
    cx.simulate_keystrokes("ctrl-w w");
    assert_eq!(panes(&ws, cx), ["b.txt*", "a.txt", ""]);
    cx.simulate_keystrokes("ctrl-w shift-w");
    assert_eq!(panes(&ws, cx), ["b.txt", "a.txt", "*"]);

    // :q on the last tab of a pane closes the pane, not med; the keys go
    // to the pane before it.
    cx.simulate_keystrokes(": q enter");
    assert_eq!(panes(&ws, cx), ["b.txt", "a.txt*"]);

    // A pane closed keeps its tabs, in the pane that gets the keys.
    cx.simulate_keystrokes(": e space b . t x t enter");
    assert_eq!(panes(&ws, cx), ["", "b.txt*"]);
    cx.simulate_keystrokes("ctrl-w h ctrl-w c");
    assert_eq!(panes(&ws, cx), ["b.txt*"]);
    assert_eq!(tab_titles(&ws, cx), ["a.txt", "b.txt"]);
    cx.simulate_keystrokes("ctrl-w c");
    assert_eq!(panes(&ws, cx), ["b.txt*"]);
    assert!(
        message(&ws, cx).contains("last pane"),
        "{}",
        message(&ws, cx)
    );

    // :only takes the others' tabs in, from the top left.
    cx.simulate_keystrokes(": v s enter : e space a . t x t enter");
    cx.simulate_keystrokes(": s p enter : e space b . t x t enter");
    assert_eq!(panes(&ws, cx), ["", "a.txt", "b.txt*"]);
    cx.simulate_keystrokes(": o n l y enter");
    assert_eq!(panes(&ws, cx), ["b.txt*"]);
    assert_eq!(tab_titles(&ws, cx), ["b.txt", "a.txt"]);
}

fn active_name(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    active_file(workspace, cx)
        .and_then(|path| Some(path.file_name()?.to_string_lossy().into_owned()))
        .unwrap_or_default()
}

#[gpui::test]
fn ctrl_caret_goes_back_to_the_tab_shown_before(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n"), ("b.txt", "b\n"), ("c.txt", "c\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);

    // No tab was shown before the first.
    cx.simulate_keystrokes("ctrl-^");
    assert_eq!(active_name(&ws, cx), "a.txt");
    assert!(
        message(&ws, cx).contains("No alternate tab"),
        "{}",
        message(&ws, cx)
    );

    cx.simulate_keystrokes(": e space b . t x t enter : e space c . t x t enter");
    assert_eq!(tab_titles(&ws, cx), ["a.txt", "b.txt", "c.txt"]);
    // To and fro between two, by either key and by name.
    cx.simulate_keystrokes("ctrl-^");
    assert_eq!(active_name(&ws, cx), "b.txt");
    cx.simulate_keystrokes("ctrl-6");
    assert_eq!(active_name(&ws, cx), "c.txt");
    cx.simulate_keystrokes(": b # enter");
    assert_eq!(active_name(&ws, cx), "b.txt");

    // The tab shown is closed: the one before it is still the way back.
    cx.simulate_keystrokes("g t g t");
    assert_eq!(active_name(&ws, cx), "a.txt");
    cx.simulate_keystrokes(": b d enter");
    assert_eq!(active_name(&ws, cx), "b.txt");
    cx.simulate_keystrokes("ctrl-^");
    assert_eq!(active_name(&ws, cx), "c.txt");

    // A tab that is closed is not gone back to.
    cx.simulate_keystrokes(": t a b o n l y enter");
    assert_eq!(tab_titles(&ws, cx), ["c.txt"]);
    cx.simulate_keystrokes("ctrl-^");
    assert_eq!(active_name(&ws, cx), "c.txt");
    assert!(
        message(&ws, cx).contains("No alternate tab"),
        "{}",
        message(&ws, cx)
    );

    // Each pane has its own.
    cx.simulate_keystrokes(": e space a . t x t enter ctrl-w v");
    cx.simulate_keystrokes(": e space b . t x t enter ctrl-^");
    assert_eq!(panes(&ws, cx), ["a.txt", "b.txt*"]);
    cx.simulate_keystrokes("ctrl-w h ctrl-^");
    assert_eq!(panes(&ws, cx), ["c.txt*", "b.txt"]);
}

#[gpui::test]
fn a_new_tab_is_empty_until_a_file_is_opened_in_it(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n"), ("b.txt", "b\n"), ("c.txt", "c\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let count = |cx: &mut VisualTestContext| tab_titles(&ws, cx).len();

    cx.simulate_keystrokes(": t a b n e w enter");
    assert_eq!(count(cx), 2);
    assert_eq!(active_file(&ws, cx), None);
    // An empty tab is one already.
    cx.simulate_keystrokes(": e n e w enter cmd-n");
    assert_eq!(count(cx), 2);

    // The file opened next takes its place.
    cx.simulate_keystrokes(": e space b . t x t enter");
    assert_eq!(tab_titles(&ws, cx), ["a.txt", "b.txt"]);
    cx.simulate_keystrokes("cmd-n");
    assert_eq!(count(cx), 3);
    assert_eq!(active_file(&ws, cx), None);
    cx.simulate_keystrokes("ctrl-^");
    assert_eq!(active_name(&ws, cx), "b.txt");

    // With a name, the file in a tab.
    cx.simulate_keystrokes(": t a b e space c . t x t enter");
    assert_eq!(active_name(&ws, cx), "c.txt");
    assert_eq!(count(cx), 4);
}

#[gpui::test]
fn the_other_tabs_of_a_pane_are_closed(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n"), ("b.txt", "b\n"), ("c.txt", "c\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    cx.simulate_keystrokes(": e space b . t x t enter i x escape");
    cx.simulate_keystrokes(": e space c . t x t enter");
    assert_eq!(tab_titles(&ws, cx), ["a.txt", "b.txt", "c.txt"]);

    // The one with unsaved changes stays, and is said to.
    cx.simulate_keystrokes(": t a b o enter");
    assert_eq!(tab_titles(&ws, cx), ["b.txt", "c.txt"]);
    assert_eq!(active_name(&ws, cx), "c.txt");
    assert!(
        message(&ws, cx).contains("1 tab(s) with unsaved changes"),
        "{}",
        message(&ws, cx)
    );
    cx.simulate_keystrokes(": t a b o ! enter");
    assert_eq!(tab_titles(&ws, cx), ["c.txt"]);
    assert_eq!(project.read("b.txt"), "b\n");

    // Only the pane that has the keys loses tabs.
    cx.simulate_keystrokes("ctrl-w v : e space a . t x t enter : e space b . t x t enter");
    assert_eq!(tab_titles(&ws, cx), ["a.txt", "b.txt"]);
    cx.simulate_keystrokes("cmd-alt-t");
    assert_eq!(tab_titles(&ws, cx), ["b.txt"]);
    assert_eq!(panes(&ws, cx), ["c.txt", "b.txt*"]);
}

#[gpui::test]
fn an_editor_of_another_pane_that_gets_keys_is_the_focused_one(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\ntwo\n"), ("b.txt", "three\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    cx.simulate_keystrokes("ctrl-w v : e space b . t x t enter");
    assert_eq!(panes(&ws, cx), ["a.txt", "b.txt*"]);

    // As a click in it would: the keyboard goes to the left editor.
    let left = ws.read_with(cx, |ws, cx| {
        let infos = ws.pane_infos(cx);
        assert!(!infos[0].focused);
        ws.find_editor(&project.path("a.txt"), cx).unwrap()
    });
    cx.update(|window, cx| gpui::Focusable::focus_handle(left.read(cx), cx).focus(window, cx));
    cx.simulate_keystrokes("j");
    assert_eq!(panes(&ws, cx), ["a.txt*", "b.txt"]);
    assert_eq!(cursor(&ws, cx), (2, 1));
}

#[gpui::test]
fn programs_see_the_panes_and_work_in_them(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n"), ("b.txt", "two\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    cx.simulate_keystrokes("ctrl-w v : e space b . t x t enter");

    let said = eval_here(&ws, "(map (fn (pane) (get pane :focused)) (panes))", cx);
    assert_eq!(said, "(false true)");

    // The function works in the left pane; the right one keeps the keys.
    let said = eval_here(
        &ws,
        "(with-pane 0 (fn () (open-scratch \"notes\" \"hi\") (scratch-name)))",
        cx,
    );
    assert_eq!(said, "\"notes\"");
    assert_eq!(panes(&ws, cx), ["notes", "b.txt*"]);
    assert_eq!(text(&ws, cx), "two\n");
    let said = eval_here(&ws, "(with-pane 5 (fn () 1))", cx);
    assert!(said.contains("no pane 5"), "{said}");

    // What the function changes there is not the keys' tab's: a hook that
    // draws in the other pane is not set off again by it.
    eval_here(
        &ws,
        "(def moves 0)
         (add-hook 'cursor-moved
           (fn () (set! moves (+ moves 1))
                  (with-pane 0 (fn () (open-scratch \"notes\" (str moves))))))",
        cx,
    );
    cx.simulate_keystrokes("l");
    cx.run_until_parked();
    assert_eq!(eval_here(&ws, "moves", cx), "1");
    assert_eq!(
        eval_here(&ws, "(with-pane 0 (fn () (buffer-text)))", cx),
        "\"1\\n\""
    );
    assert_eq!(eval_here(&ws, "(scratch-name)", cx), "nil");
}

#[gpui::test]
fn programs_rename_their_tabs_in_place(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    eval_here(
        &ws,
        "(do (open-scratch \"one\" \"hi\") (open-scratch \"two\" \"there\"))",
        cx,
    );
    assert_eq!(tab_titles(&ws, cx), ["a.txt", "one", "two"]);

    // The tab keeps its place and its text.
    let said = eval_here(&ws, "(message (rename-scratch \"three\"))", cx);
    assert_eq!(said, "three");
    assert_eq!(tab_titles(&ws, cx), ["a.txt", "one", "three"]);
    assert_eq!(text(&ws, cx), "there\n");
    assert_eq!(eval_here(&ws, "(message (scratch-name))", cx), "three");
    assert_eq!(
        eval_here(&ws, "(message (rename-scratch \"three\"))", cx),
        "three"
    );

    // No two tabs have a name, and a file's tab has none to change.
    let said = eval_here(&ws, "(rename-scratch \"one\")", cx);
    assert!(said.contains("a tab is called one already"), "{said}");
    eval_here(
        &ws,
        &format!("(open-file \"{}\")", project.path("a.txt").display()),
        cx,
    );
    let said = eval_here(&ws, "(rename-scratch \"four\")", cx);
    assert!(said.contains("no program's"), "{said}");
    assert_eq!(tab_titles(&ws, cx), ["a.txt", "one", "three"]);
}

#[gpui::test]
fn dired_offers_the_listing_in_the_next_pane(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("left/a.txt", "a\n"),
        ("left/b.txt", "b\n"),
        ("right/c.txt", "c\n"),
    ]);
    let (ws, cx) = open_with(&[DIRED], &project, &["left/a.txt"], cx);
    let (left, right) = (project.path("left"), project.path("right"));
    let offered = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        assert!(shown("dired-prompt", cx));
        eval_here(&ws, "(input-text 'dired-prompt 'text)", cx)
    };
    cx.simulate_keystrokes("space -");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "a.txt\nb.txt\n");

    // A listing beside it, in a pane of its own.
    cx.simulate_keystrokes("ctrl-w v");
    eval_here(
        &ws,
        &format!("(dired-show \"{}\" nil)", right.display()),
        cx,
    );
    let (left_tab, right_tab) = (
        format!("{}/", left.display()),
        format!("{}/", right.display()),
    );
    assert_eq!(panes(&ws, cx), [left_tab.clone(), format!("{right_tab}*")]);

    // As in Emacs, by default R offers the listing's own directory.
    cx.simulate_keystrokes("ctrl-w h R");
    assert_eq!(offered(cx), format!("{left_tab:?}"));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();

    // With dired-dwim-target, the other pane's; enter moves the file there,
    // and both listings show it, the keys staying in this one.
    lisp("(set! dired-dwim-target true)", cx);
    cx.simulate_keystrokes("R");
    assert_eq!(offered(cx), format!("{right_tab:?}"));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(project.path("right/a.txt").is_file());
    assert!(!project.path("left/a.txt").exists());
    assert_eq!(text(&ws, cx), "b.txt\n");
    assert_eq!(panes(&ws, cx), [format!("{left_tab}*"), right_tab.clone()]);
    let there = eval_here(&ws, "(with-pane 1 (fn () (lines (buffer-text))))", cx);
    assert_eq!(there, r#"("a.txt" "c.txt")"#);

    // C copies back the same way; with no other listing up, a listing
    // offers its own directory again.
    // The cursor stayed on c.txt there, which is the second line now.
    cx.simulate_keystrokes("ctrl-w l");
    assert_eq!(cursor(&ws, cx), (2, 1));
    cx.simulate_keystrokes("g g C");
    assert_eq!(offered(cx), format!("{left_tab:?}"));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(project.read("left/a.txt"), "a\n");
    cx.simulate_keystrokes("ctrl-w o");
    cx.run_until_parked();
    cx.simulate_keystrokes("C");
    assert_eq!(offered(cx), format!("{right_tab:?}"));
}

#[gpui::test]
fn two_listings_side_by_side_by_keys(cx: &mut TestAppContext) {
    let project = Project::new(&[("x.txt", "x\n"), ("sub/y.txt", "y\n")]);
    let (ws, cx) = open_with(&[DIRED, TREE], &project, &["x.txt"], cx);
    lisp("(set! dired-dwim-target true)", cx);
    let root = format!("{}/", project.0.display());
    let sub = format!("{}/", project.path("sub").display());

    cx.simulate_keystrokes("space -");
    cx.run_until_parked();
    assert_eq!(panes(&ws, cx), [format!("{root}*")]);

    // In a new pane, space - has no file to go from: it lists the root,
    // which comes over from the pane it was in. enter goes down from there.
    cx.simulate_keystrokes("ctrl-w v space -");
    cx.run_until_parked();
    assert_eq!(panes(&ws, cx), ["x.txt".to_string(), format!("{root}*")]);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(panes(&ws, cx), ["x.txt".to_string(), format!("{sub}*")]);

    // Back on the left, space - lists x.txt's directory again.
    cx.simulate_keystrokes("ctrl-w h space -");
    cx.run_until_parked();
    assert_eq!(panes(&ws, cx), [format!("{root}*"), sub.clone()]);
    cx.simulate_keystrokes("R");
    cx.run_until_parked();
    assert_eq!(
        eval_here(&ws, "(input-text 'dired-prompt 'text)", cx),
        format!("{sub:?}")
    );
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();

    // A click in the other pane gives it the keys, before any key does:
    // a shortcut that is no key of the editor's acts on it too.
    let width = cx.update(|window, _| f32::from(window.viewport_size().width));
    cx.simulate_click(point(px(width - 40.), px(TITLE + 60.)), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(panes(&ws, cx), [root.clone(), format!("{sub}*")]);
    // Past the file tree, at the left, which is 260 wide.
    cx.simulate_click(point(px(300.), px(TITLE + 60.)), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(panes(&ws, cx), [format!("{root}*"), sub.clone()]);

    // Reading the disk again goes into the other listing's pane, and the
    // keyboard stays where it was: here in the file tree.
    cx.simulate_keystrokes("space e");
    cx.run_until_parked();
    assert_eq!(eval_here(&ws, "(panel-focused? 'tree)", cx), "true");
    fs::write(project.path("sub/z.txt"), "z\n").unwrap();
    ws.update_in(cx, |ws, window, cx| {
        ws.run_command(
            "workspace.sync",
            &crate::commands::Args::default(),
            window,
            cx,
        )
    });
    cx.run_until_parked();
    assert_eq!(eval_here(&ws, "(panel-focused? 'tree)", cx), "true");
    assert_eq!(panes(&ws, cx), [format!("{root}*"), sub.clone()]);
    let there = eval_here(&ws, "(with-pane 1 (fn () (lines (buffer-text))))", cx);
    assert_eq!(there, r#"("y.txt" "z.txt")"#);
}

/// The terminal shown in the focused pane, if one is.
fn active_terminal(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Option<Entity<crate::terminal::TermView>> {
    workspace.read_with(cx, |ws, _| {
        ws.active_item().and_then(|item| item.terminal().cloned())
    })
}

/// Run until `done` says so of the terminal shown, which is told what
/// its program does from a thread of its own.
fn wait_for_terminal(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
    done: impl Fn(&crate::terminal::TermView) -> bool,
) {
    let terminal = active_terminal(workspace, cx).expect("a terminal is shown");
    for _ in 0..500 {
        cx.executor().advance_clock(Duration::from_millis(10));
        cx.run_until_parked();
        if terminal.read_with(cx, |terminal, _| done(terminal)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the terminal never got there");
}

#[gpui::test]
fn a_terminal_runs_in_a_pane_of_its_own(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);

    // A command, in the project's root, in a pane below; the keys go to it.
    cx.simulate_keystrokes(": t e r m i n a l space p w d enter");
    let panes = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.pane_infos(cx).len());
    assert_eq!(panes(cx), 2);
    assert!(active_terminal(&ws, cx).is_some());
    assert_eq!(active_file(&ws, cx), None, "a terminal is no editor");
    wait_for_terminal(&ws, cx, |terminal| !terminal.is_running());
    let terminal = active_terminal(&ws, cx).unwrap();
    let screen = terminal.read_with(cx, |terminal, _| terminal.screen());
    assert_eq!(screen.line_text(0), project.0.display().to_string());
    assert_eq!(tab_titles(&ws, cx), ["pwd [exited]"]);

    // Done, a key closes it, and its pane with it.
    cx.simulate_keystrokes("enter");
    assert_eq!(panes(cx), 1);
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));
}

#[gpui::test]
fn a_terminal_can_open_as_a_tab(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let panes = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.pane_infos(cx).len());
    let terminal = |cx: &mut VisualTestContext| {
        ws.update_in(cx, |ws, window, cx| {
            let args = crate::commands::Args::default();
            ws.run_command("workspace.terminal", &args, window, cx);
        });
        cx.run_until_parked();
    };
    lisp("(set-option 'terminal-split nil)", cx);

    // A command, in a tab of the pane being edited; done, a key closes
    // the tab, and the pane and the file stay.
    cx.simulate_keystrokes(": t e r m i n a l space p w d enter");
    assert_eq!(panes(cx), 1);
    assert!(active_terminal(&ws, cx).is_some());
    wait_for_terminal(&ws, cx, |terminal| !terminal.is_running());
    assert_eq!(tab_titles(&ws, cx), ["a.txt", "pwd [exited]"]);
    cx.simulate_keystrokes("enter");
    assert_eq!(panes(cx), 1);
    assert_eq!(tab_titles(&ws, cx), ["a.txt"]);
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));

    // The shell: from it, back to the tab before; from there, to it again.
    terminal(cx);
    assert!(terminal_live(&ws, cx));
    assert_eq!(tab_titles(&ws, cx).len(), 2);
    terminal(cx);
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));
    terminal(cx);
    assert!(terminal_live(&ws, cx));
    assert_eq!((panes(cx), tab_titles(&ws, cx).len()), (1, 2));

    // A program says where, over the option; the option takes no other way.
    eval_here(&ws, r#"(open-terminal "cat" nil :split 'right)"#, cx);
    assert_eq!(panes(cx), 2);
    let wrong = cx.update(|_, cx| crate::script::eval("(set-option 'terminal-split 'up)", cx));
    assert!(wrong.is_err());
    let wrong = cx.update(|_, cx| crate::script::eval(r#"(open-terminal "cat" :left)"#, cx));
    assert!(wrong.is_err());
}

/// Whether the terminal shown takes the keys itself: not in normal mode.
fn terminal_live(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    workspace.read_with(cx, |ws, _| {
        let item = ws.active_item();
        item.is_some_and(|item| item.terminal().is_some() && item.editor().is_none())
    })
}

#[gpui::test]
fn a_terminal_has_a_normal_mode_as_in_vim(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    cx.simulate_keystrokes(": t e r m i n a l space c a t enter");
    assert!(terminal_live(&ws, cx));

    // Typed text, and keys that are no text, go to the program: `cat`
    // has the line back.
    cx.simulate_input("héllo 中文");
    cx.simulate_keystrokes("enter");
    wait_for_terminal(&ws, cx, |terminal| {
        // Once as the pty echoes it, once as `cat` writes it.
        let screen = terminal.screen();
        let lines = (0..screen.rows).filter(|line| screen.line_text(*line) == "héllo 中文");
        lines.count() == 2
    });

    // `ctrl-\ ctrl-n`: normal mode, in the same tab, in a copy of what
    // went by, the cursor where the terminal's is.
    cx.simulate_keystrokes("ctrl-\\ ctrl-n");
    assert!(active_terminal(&ws, cx).is_some(), "the same tab");
    assert!(!terminal_live(&ws, cx));
    assert_eq!(mode(&ws, cx), Mode::Normal);
    assert_eq!(text(&ws, cx), "héllo 中文\nhéllo 中文\n");
    // The empty line the terminal's cursor is on ends the text, as the
    // end of a file does: the cursor is on the line before.
    assert_eq!(cursor(&ws, cx), (2, 1));
    cx.simulate_keystrokes("k");
    assert_eq!(cursor(&ws, cx), (1, 1));
    assert!(!dirty(&ws, cx));

    // `i`: the terminal has the keys again.
    cx.simulate_keystrokes("i");
    assert!(terminal_live(&ws, cx));

    // From normal mode, the keys of a pane: `ctrl-w k` to the file above;
    // `space t`, back to the terminal, out of normal mode.
    cx.simulate_keystrokes("ctrl-\\ ctrl-n ctrl-w k");
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));
    cx.simulate_keystrokes("space t");
    assert!(terminal_live(&ws, cx));
    let panes = ws.read_with(cx, |ws, cx| ws.pane_infos(cx).len());
    assert_eq!(panes, 2, "no new terminal");

    // `ctrl-d` ends `cat`; what it wrote can still be read.
    cx.simulate_keystrokes("ctrl-d");
    wait_for_terminal(&ws, cx, |terminal| !terminal.is_running());
    cx.simulate_keystrokes("ctrl-\\ ctrl-n");
    assert_eq!(mode(&ws, cx), Mode::Normal);
    assert!(text(&ws, cx).starts_with("héllo 中文\n"));
    // Back to the terminal, a key closes it.
    cx.simulate_keystrokes("i enter");
    let panes = ws.read_with(cx, |ws, cx| ws.pane_infos(cx).len());
    assert_eq!(panes, 1);
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));
}

/// The weights of the window's top split, rounded to hundredths.
fn top_weights(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<f32> {
    ws.read_with(cx, |ws, _| match ws.layout() {
        crate::pane::Layout::Split(_, _, weights) => {
            weights.iter().map(|w| (w * 100.).round() / 100.).collect()
        }
        crate::pane::Layout::Pane(_) => Vec::new(),
    })
}

#[gpui::test]
fn tabs_and_panes_move_and_resize(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n"), ("b.txt", "two\n")]);
    let (ws, cx) = open(&project, &["a.txt", "b.txt"], cx);
    let files = |cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            let infos = ws.pane_infos(cx).into_iter();
            infos
                .map(|info| (info.path, info.focused))
                .collect::<Vec<_>>()
        })
    };
    let (a, b) = (project.path("a.txt"), project.path("b.txt"));
    let run = |name: &str, cx: &mut VisualTestContext| {
        ws.update_in(cx, |ws, window, cx| {
            ws.run_command(name, &crate::commands::Args::default(), window, cx)
        });
        cx.run_until_parked();
    };

    // The tab shown to a new pane on the right, and the keys with it.
    let shown = active_file(&ws, cx).unwrap();
    let other = if shown == a { b.clone() } else { a.clone() };
    cx.simulate_keystrokes("ctrl-w shift-l");
    assert_eq!(
        files(cx),
        [(Some(other.clone()), false), (Some(shown.clone()), true)]
    );
    // Back to the left: the pane it leaves has no tab, and closes.
    cx.simulate_keystrokes("ctrl-w shift-h");
    assert_eq!(files(cx), [(Some(shown.clone()), true)]);
    assert_eq!(tab_titles(&ws, cx).len(), 2);
    // A pane's only tab, with no pane that way, stays.
    run("workspace.move_tab_right", cx);
    cx.simulate_keystrokes("ctrl-w shift-l");
    assert_eq!(files(cx).len(), 2);
    assert!(message(&ws, cx).starts_with("There is no pane that way"));

    // Below, and up again to a pane of its own above.
    cx.simulate_keystrokes("ctrl-w shift-h ctrl-w shift-j");
    let panes = files(cx);
    assert_eq!(panes.len(), 2);
    assert!(panes[1].1, "the keys went down with the tab");
    cx.simulate_keystrokes("ctrl-w shift-k");
    assert_eq!(files(cx).len(), 1);

    // A terminal moves as a file does.
    eval_here(&ws, r#"(open-terminal "cat" nil :split nil)"#, cx);
    run("workspace.move_tab_right", cx);
    let terminals = |cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            let infos = ws.pane_infos(cx).into_iter();
            infos
                .map(|info| info.terminal.is_some())
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(terminals(cx), [false, true]);

    // Exchanged, and rotated round: the keys stay with the terminal.
    run("workspace.exchange_pane", cx);
    assert_eq!(terminals(cx), [true, false]);
    assert!(files(cx)[0].1);
    run("workspace.rotate_panes", cx);
    assert_eq!(terminals(cx), [false, true]);
    assert!(files(cx)[1].1);

    // Wider by three twentieths of the row, from the pane beside it; as
    // even again; no pane above or below to take room from.
    run("workspace.pane_left", cx);
    assert_eq!(files(cx)[0], (Some(shown.clone()), true));
    cx.simulate_keystrokes("3 ctrl-w >");
    assert_eq!(top_weights(&ws, cx), [1.3, 0.7]);
    cx.simulate_keystrokes("ctrl-w <");
    assert_eq!(top_weights(&ws, cx), [1.2, 0.8]);
    cx.simulate_keystrokes("ctrl-w =");
    assert_eq!(top_weights(&ws, cx), [1.0, 1.0]);
    cx.simulate_keystrokes("ctrl-w +");
    assert!(message(&ws, cx).starts_with("There is no pane above or below"));

    // The line between the two, dragged a quarter of the window right.
    let size = cx.update(|window, _| window.viewport_size());
    let y = size.height / 2.;
    let line = point(size.width / 2., y);
    let to = point(size.width * 0.75, y);
    cx.simulate_mouse_down(line, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_move(
        point(line.x + px(10.), y),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    cx.simulate_mouse_move(to, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_up(to, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.run_until_parked();
    let weights = top_weights(&ws, cx);
    assert!(
        weights[0] > 1.4 && weights[0] < 1.6,
        "the line went where it was dragged: {weights:?}"
    );
}

#[gpui::test]
fn bang_runs_a_command_into_a_tab(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n"), ("sub/b.txt", "two\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let output = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            let tabs = ws.scratch_tabs(cx);
            let found = tabs
                .into_iter()
                .find(|(name, _, _)| name == crate::workspace::SHELL_OUTPUT);
            found.map(|(_, _, text)| text)
        })
    };

    // Typed after `:`, with no space after the `!`; the tab is in the
    // pane being edited, which is not split.
    cx.simulate_keystrokes(": ! e c h o space h i enter");
    let done = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        output(ws, cx).is_some_and(|text| text.contains("[exit"))
    };
    assert!(wait_for(cx, |cx| done(&ws, cx)), "{:?}", output(&ws, cx));
    assert_eq!(output(&ws, cx).unwrap(), "$ echo hi\n\nhi\n[exit 0]\n");
    assert_eq!(tab_titles(&ws, cx), ["a.txt", "shell output"]);
    assert_eq!(ws.read_with(cx, |ws, cx| ws.pane_infos(cx).len()), 1);
    assert_eq!(message(&ws, cx), ":!echo hi: exit 0");

    // In the project's root, stdout and stderr as they came, and how it
    // ended; the same tab again.
    let command = "ls sub; echo wrong >&2; echo after; exit 3";
    ws.update_in(cx, |ws, window, cx| {
        let args = crate::commands::Args {
            arg: command.into(),
            ..Default::default()
        };
        ws.run_command("workspace.shell", &args, window, cx);
    });
    assert!(wait_for(cx, |cx| done(&ws, cx)), "{:?}", output(&ws, cx));
    assert_eq!(
        output(&ws, cx).unwrap(),
        format!("$ {command}\n\nb.txt\nwrong\nafter\n[exit 3]\n")
    );
    assert_eq!(tab_titles(&ws, cx), ["a.txt", "shell output"]);

    // With nothing to run, a word on how to use it.
    cx.simulate_keystrokes(": ! enter");
    assert!(
        message(&ws, cx).starts_with("Give :! a command"),
        "{}",
        message(&ws, cx)
    );
}

#[gpui::test]
fn programs_drive_terminals(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n"), ("sub/b.txt", "two\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);

    // A command, in a directory of the project, told when it is done.
    let id = eval_here(
        &ws,
        r#"(do (def done nil)
               (add-hook 'terminal-exited (fn (id code) (set! done (list id code))))
               (def t (open-terminal "pwd; read line; echo got $line; exit 3" "sub"))
               (message t))"#,
        cx,
    );
    assert!(id.parse::<u64>().is_ok(), "a number: {id}");
    assert!(terminal_live(&ws, cx));
    let said = eval_here(
        &ws,
        "(message (map (fn (t) (get t :running)) (terminals)))",
        cx,
    );
    assert_eq!(said, "(true)");
    let said = eval_here(
        &ws,
        "(message (map (fn (p) (get p :terminal)) (panes)))",
        cx,
    );
    assert_eq!(said, format!("(nil {id})"));

    // What it is sent, it reads as typed.
    eval_here(&ws, r#"(terminal-send t "hi\r")"#, cx);
    wait_for_terminal(&ws, cx, |terminal| !terminal.is_running());
    cx.run_until_parked();
    assert_eq!(eval_here(&ws, "(message done)", cx), format!("({id} 3)"));
    let text = eval_here(&ws, "(message (terminal-text t))", cx);
    assert!(
        text.contains(&project.path("sub").display().to_string()),
        "{text}"
    );
    assert!(text.contains("got hi"), "{text}");
    let said = eval_here(&ws, "(message (get (first (terminals)) :exit))", cx);
    assert_eq!(said, "3");
    assert_eq!(
        eval_here(&ws, r#"(message (terminal-send t "more"))"#, cx),
        "false"
    );

    // Closed, it is gone, and the keys stay where they were.
    eval_here(&ws, "(focus-editor)", cx);
    eval_here(&ws, "(with-pane 0 (fn () (focus-editor)))", cx);
    assert_eq!(eval_here(&ws, "(message (close-terminal t))", cx), "true");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.pane_infos(cx).len()), 1);
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));
    assert_eq!(eval_here(&ws, "(message (close-terminal t))", cx), "false");
    let said = eval_here(&ws, r#"(terminal-send t "x")"#, cx);
    assert!(said.contains("there is no terminal"), "{said}");

    // With nothing to run, the terminal still running; keys stop what it
    // runs, and then there is none, so a new one, with the shell.
    let first = eval_here(&ws, "(do (def s (open-terminal \"cat\")) (message s))", cx);
    let again = eval_here(&ws, "(message (open-terminal))", cx);
    assert_eq!(first, again, "the one still running");
    eval_here(&ws, r#"(terminal-keys s "<C-c>")"#, cx);
    let running = |cx: &mut VisualTestContext| {
        eval_here(
            &ws,
            "(message (map (fn (t) (get t :running)) (terminals)))",
            cx,
        )
    };
    for _ in 0..500 {
        cx.executor().advance_clock(Duration::from_millis(10));
        if running(cx) == "(false)" {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(running(cx), "(false)", "ctrl-c stopped cat");
    let shell = eval_here(&ws, "(message (open-terminal))", cx);
    assert_ne!(first, shell);
    assert_eq!(running(cx), "(false true)");
}

/// The panels in tabs of docs/lisp.md, and their keys and hook.
#[gpui::test]
fn the_panel_tabs_of_the_docs_run(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n")]);
    let docs = include_str!("../../../docs/lisp.md");
    let example = |start: &str| {
        let rest = docs
            .split(start)
            .nth(1)
            .expect("the example is in the docs");
        format!("{start}{}", rest.split("```").next().unwrap())
    };
    let tabs = example("(defpanel 'pr :at 'tab");
    let keys = example("(defcommand \"user.pr-refresh\"");
    let (ws, cx) = open(&project, &["a.txt"], cx);
    eval_here(&ws, &format!("(do {tabs} {keys})"), cx);
    assert_eq!(tab_titles(&ws, cx), ["#15"]);
    assert_eq!(panes(&ws, cx).len(), 2);

    cx.simulate_keystrokes("r");
    cx.run_until_parked();
    assert_eq!(message(&ws, cx), "Fetching #15");
    ws.update_in(cx, |ws, window, cx| {
        ws.run_command(
            "workspace.quit",
            &crate::commands::Args::default(),
            window,
            cx,
        );
    });
    cx.run_until_parked();
    assert_eq!(message(&ws, cx), "#15 closed");
}

/// The `:make` of docs/lisp.md, with a build that fails at once.
#[gpui::test]
fn the_make_of_the_docs_runs(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n")]);
    let docs = include_str!("../../../docs/lisp.md");
    let example = docs
        .split("```lisp\n(def make-terminal nil)")
        .nth(1)
        .and_then(|rest| rest.split("```").next())
        .expect("the example is in the docs");
    let example = format!("(def make-terminal nil){example}").replace("cargo build", "exit 2");
    let (ws, cx) = open(&project, &["a.txt"], cx);
    eval_here(&ws, &format!("(do {example})"), cx);

    for _ in 0..2 {
        cx.simulate_keystrokes("space b");
        // The keys went back to the file, and the build is below it.
        assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));
        assert_eq!(ws.read_with(cx, |ws, cx| ws.pane_infos(cx).len()), 2);
        for _ in 0..500 {
            cx.executor().advance_clock(Duration::from_millis(10));
            cx.run_until_parked();
            if message(&ws, cx) == "The build failed: 2" {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(message(&ws, cx), "The build failed: 2");
    }
}

/// A listing that was up before the init file ran again is not known to
/// oil as it is now: writing it changes no file, whatever was edited.
#[gpui::test]
fn an_oil_listing_from_before_the_init_file_ran_again_changes_nothing(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n"), ("b.txt", "b\n")]);
    let (ws, cx) = open_with(&[OIL], &project, &["a.txt"], cx);
    cx.simulate_keystrokes("space -");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "a.txt\nb.txt\n");

    cx.update(|_, cx| {
        crate::script::run_init(&project.path("nope.mlisp"), cx);
        bind_example_keys(cx);
        crate::script::eval(&program(OIL), cx).unwrap();
    });
    cx.simulate_keystrokes("g g c c");
    cx.simulate_input("c.txt");
    cx.simulate_keystrokes("escape j d d : w enter");
    cx.run_until_parked();
    assert!(!shown("oil-confirm", cx));
    assert_eq!(message(&ws, cx), "Nothing to change");
    assert_eq!(project.read("a.txt"), "a\n");
    assert_eq!(project.read("b.txt"), "b\n");
    assert!(!project.path("c.txt").exists());
}

/// `examples/oil.mlisp`: a directory as a buffer to edit, as oil.nvim.
#[gpui::test]
fn edits_directories_as_oil_does(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        ("b.txt", "b\n"),
        (".hidden", "h\n"),
        ("dir/inner.txt", "inner\n"),
    ]);
    let forever = "(set! oil-delete-forever true)";
    let (ws, cx) = open_with(&[OIL, forever], &project, &["a.txt"], cx);
    let root = project.0.display().to_string();
    let listing = format!("oil://{root}/");
    let inner = format!("oil://{root}/dir/");
    let write = |cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(": w enter");
        cx.run_until_parked();
    };
    let asked = |cx: &mut VisualTestContext| {
        lisp(
            "(map (fn (a) (str (oil-verb a) \" \" (get a :label))) (get oil-asking :actions))",
            cx,
        )
    };

    // space - lists the file's directory, the cursor on its line; what
    // starts with a dot waits for g .
    cx.simulate_keystrokes("space -");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "dir/\na.txt\nb.txt\n");
    assert_eq!(cursor(&ws, cx), (2, 1));
    assert_eq!(tab_titles(&ws, cx), ["a.txt", listing.as_str()]);
    assert_eq!(active_file(&ws, cx), None);
    cx.simulate_keystrokes("g .");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "dir/\n.hidden\na.txt\nb.txt\n");
    assert_eq!(cursor(&ws, cx), (3, 1));
    cx.simulate_keystrokes("g .");
    cx.run_until_parked();
    assert_eq!(cursor(&ws, cx), (2, 1));

    // A name changed in place moves its file, a line taken out deletes
    // it, and a line put in makes a file, or a directory: once the popup
    // has said what, and y.
    cx.simulate_keystrokes("c c");
    cx.simulate_input("c.txt");
    cx.simulate_keystrokes("escape j d d o");
    cx.simulate_input("notes.md");
    cx.simulate_keystrokes("escape o");
    cx.simulate_input("sub/");
    cx.simulate_keystrokes("escape");
    assert!(dirty(&ws, cx));
    write(cx);
    assert!(shown("oil-confirm", cx));
    assert_eq!(
        asked(cx),
        r#"("DELETE b.txt" "CREATE notes.md" "CREATE sub/" "MOVE a.txt → c.txt")"#
    );
    cx.simulate_keystrokes("y");
    cx.run_until_parked();
    assert!(!shown("oil-confirm", cx));
    assert_eq!(message(&ws, cx), "2 made, 1 moved, 1 deleted");
    assert_eq!(project.read("c.txt"), "a\n");
    assert_eq!(project.read("notes.md"), "");
    assert!(project.path("sub").is_dir());
    assert!(!project.path("a.txt").exists() && !project.path("b.txt").exists());
    assert_eq!(text(&ws, cx), "dir/\nsub/\nc.txt\nnotes.md\n");
    assert!(!dirty(&ws, cx));
    // The tab of a.txt went with it.
    assert_eq!(tab_titles(&ws, cx), ["c.txt", listing.as_str()]);

    // What cannot all be done is not done at all; n does nothing.
    cx.simulate_keystrokes("g g j c c");
    cx.simulate_input("dir/");
    cx.simulate_keystrokes("escape");
    write(cx);
    assert_eq!(message(&ws, cx), "two lines say dir");
    assert!(!shown("oil-confirm", cx));
    cx.simulate_keystrokes("u");
    assert_eq!(text(&ws, cx), "dir/\nsub/\nc.txt\nnotes.md\n");
    cx.simulate_keystrokes("shift-g d d");
    write(cx);
    assert_eq!(asked(cx), r#"("DELETE notes.md")"#);
    cx.simulate_keystrokes("n");
    cx.run_until_parked();
    assert_eq!(message(&ws, cx), "Nothing done");
    assert!(project.path("notes.md").exists());
    cx.simulate_keystrokes("u");
    assert_eq!(text(&ws, cx), "dir/\nsub/\nc.txt\nnotes.md\n");

    // A line cut here and put in another listing moves its file there, and
    // one copied copies it. The listing cut from keeps its tab, having
    // changes, and the :w in the other writes both.
    cx.simulate_keystrokes("g g j j \" a d d y y g g enter");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "inner.txt\n");
    assert_eq!(
        tab_titles(&ws, cx),
        ["c.txt", listing.as_str(), inner.as_str()]
    );
    cx.simulate_keystrokes("\" a p p");
    assert_eq!(text(&ws, cx), "inner.txt\nc.txt\nnotes.md\n");
    write(cx);
    assert_eq!(
        asked(cx),
        r#"("COPY notes.md → dir/notes.md" "MOVE c.txt → dir/c.txt")"#
    );
    cx.simulate_keystrokes("y");
    cx.run_until_parked();
    assert_eq!(message(&ws, cx), "1 moved, 1 copied");
    assert_eq!(project.read("dir/c.txt"), "a\n");
    assert_eq!(project.read("dir/notes.md"), "");
    assert!(project.path("notes.md").exists() && !project.path("c.txt").exists());
    assert_eq!(text(&ws, cx), "c.txt\ninner.txt\nnotes.md\n");
    assert!(!dirty(&ws, cx));

    // - goes up, the cursor on the directory come from; the listing there
    // had all its changes written, so it is read again.
    cx.simulate_keystrokes("-");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "dir/\nsub/\nnotes.md\n");
    assert_eq!(cursor(&ws, cx), (1, 1));
    cx.run_until_parked();
    assert!(!dirty(&ws, cx));

    // A listing with changes, not shown while another's :w writes them
    // along with its own, knows only the files of its lines: one made
    // there by the other is not taken for a line taken out.
    cx.simulate_keystrokes("shift-g o");
    cx.simulate_input("keep.txt");
    cx.simulate_keystrokes("escape g g enter");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "c.txt\ninner.txt\nnotes.md\n");
    cx.simulate_keystrokes("c c");
    cx.simulate_input("../moved.txt");
    cx.simulate_keystrokes("escape");
    write(cx);
    assert_eq!(
        asked(cx),
        r#"("CREATE keep.txt" "MOVE dir/c.txt → moved.txt")"#
    );
    cx.simulate_keystrokes("y");
    cx.run_until_parked();
    assert_eq!(message(&ws, cx), "1 made, 1 moved");
    assert_eq!(project.read("moved.txt"), "a\n");
    cx.simulate_keystrokes("-");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "dir/\nsub/\nkeep.txt\nmoved.txt\nnotes.md\n");
    assert!(!dirty(&ws, cx));

    // enter on a file opens it in the listing's place; space e lists its
    // directory again, and closes the listing.
    cx.simulate_keystrokes("shift-g enter");
    cx.run_until_parked();
    assert_eq!(active_file(&ws, cx), Some(project.path("notes.md")));
    let titles = tab_titles(&ws, cx);
    assert!(
        !titles.iter().any(|title| title.starts_with("oil://")),
        "{titles:?}"
    );
    cx.simulate_keystrokes("space e");
    cx.run_until_parked();
    assert_eq!(cursor(&ws, cx), (5, 1));
    cx.simulate_keystrokes("space e");
    cx.run_until_parked();
    assert_eq!(active_file(&ws, cx), Some(project.path("notes.md")));
}

#[gpui::test]
fn keeps_the_session_of_a_project(cx: &mut TestAppContext) {
    use crate::session::{Saved, SavedAxis, SavedPane, SavedTab};
    let project = Project::new(&[
        ("a.txt", "one\ntwo\nthree\n"),
        ("b.txt", "b1\nb2\n"),
        ("c.txt", "c\n"),
        ("gone.txt", "x\n"),
    ]);
    let state = project.path(".state");
    cx.update(|cx| {
        crate::init(cx);
        let settings = cx.global_mut::<crate::Settings>();
        settings.lsp = false;
        settings.session_dir = Some(state.clone());
        bind_example_keys(cx);
    });
    let ex = |line: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(":");
        cx.simulate_input(line);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
    };
    let session = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| ws.session(cx).map(|session| session.layout))
    };
    let tab = |name: &str, line: usize, col: usize| SavedTab {
        path: project.path(name),
        line,
        col,
    };

    // a.txt (and gone.txt, shown) | b.txt, c.txt (shown) and help, with
    // the keys.
    let root = project.0.clone();
    let (ws, vcx) = cx.add_window_view(|window, cx| Workspace::new(root, Vec::new(), window, cx));
    vcx.run_until_parked();
    ex("e a.txt", vcx);
    vcx.simulate_keystrokes("j j l");
    ex("e gone.txt", vcx);
    ex("vs", vcx);
    ex("e b.txt", vcx);
    vcx.simulate_keystrokes("j");
    ex("e c.txt", vcx);
    ex("h", vcx);
    // A program's text is no file to open again.
    let before = Saved::Split(
        SavedAxis::Row,
        vec![
            Saved::Pane(SavedPane {
                tabs: vec![tab("a.txt", 2, 1), tab("gone.txt", 0, 0)],
                active: 1,
                focused: false,
            }),
            Saved::Pane(SavedPane {
                tabs: vec![tab("b.txt", 1, 0), tab("c.txt", 0, 0)],
                active: 1,
                focused: true,
            }),
        ],
    );
    assert_eq!(session(&ws, vcx), Some(before));
    ex("mks", vcx);
    assert!(
        ws.read_with(vcx, |ws, _| ws.message.clone().unwrap_or_default())
            .starts_with("Session written to"),
    );

    // Started again in the project with no file named: as it was, but
    // for the file that went.
    fs::remove_file(project.path("gone.txt")).unwrap();
    let root = project.0.clone();
    let (ws, vcx) = cx.add_window_view(|window, cx| Workspace::new(root, Vec::new(), window, cx));
    vcx.run_until_parked();
    let after = Saved::Split(
        SavedAxis::Row,
        vec![
            Saved::Pane(SavedPane {
                tabs: vec![tab("a.txt", 2, 1)],
                active: 0,
                focused: false,
            }),
            Saved::Pane(SavedPane {
                tabs: vec![tab("b.txt", 1, 0), tab("c.txt", 0, 0)],
                active: 1,
                focused: true,
            }),
        ],
    );
    assert_eq!(session(&ws, vcx), Some(after));
    assert_eq!(active_file(&ws, vcx), Some(project.path("c.txt")));
    // The panes are the panes, not just a picture of them.
    vcx.simulate_keystrokes("ctrl-w h");
    vcx.run_until_parked();
    assert_eq!(active_file(&ws, vcx), Some(project.path("a.txt")));
    assert_eq!(cursor(&ws, vcx), (3, 2));

    // Named files are opened, not the session.
    let root = project.0.clone();
    let files = vec![project.path("b.txt")];
    let (ws, vcx) = cx.add_window_view(|window, cx| Workspace::new(root, files, window, cx));
    vcx.run_until_parked();
    assert_eq!(
        session(&ws, vcx),
        Some(Saved::Pane(SavedPane {
            tabs: vec![tab("b.txt", 0, 0)],
            active: 0,
            focused: true,
        }))
    );

    // One that cannot be read is said so, and opens nothing.
    let file = crate::session::file(&state, &project.0);
    fs::write(&file, "nope").unwrap();
    let root = project.0.clone();
    let (ws, vcx) = cx.add_window_view(|window, cx| Workspace::new(root, Vec::new(), window, cx));
    vcx.run_until_parked();
    assert_eq!(session(&ws, vcx), None);
    let message = ws.read_with(vcx, |ws, _| ws.message.clone().unwrap_or_default());
    assert!(message.starts_with("Session not restored"), "{message}");
}

/// A language from the init file, over med's own of that name: its files
/// are of it, and comment and indent as it says.
#[gpui::test]
fn a_program_names_a_language_and_its_servers(cx: &mut TestAppContext) {
    let project = Project::new(&[("main.dart", "void main() {}\n"), ("a.rs", "fn a() {}\n")]);
    let program = r#"
        (deflanguage "dart" :extensions '("dart") :comment "//" :tab-width 2)
        (lsp-server "dartls" :command "dart" :args '("language-server" "--protocol=lsp")
          :languages '("dart") :settings '(:dart (:lineLength 100)))
        (lsp-server "rust-analyzer" :settings "{\"rust-analyzer\": {}}")
        (lsp-server "pylsp" :enabled false)
    "#;
    let (ws, cx) = open_with(&[program], &project, &["main.dart"], cx);
    assert_eq!(eval_in(&ws, "(buffer-language)", cx), r#""dart""#);
    cx.simulate_keystrokes("g c c");
    assert_eq!(text(&ws, cx), "// void main() {}\n");

    assert_eq!(
        lisp(
            "(map (fn (s) (get s :name)) (filter (fn (s) (get s :enabled)) (lsp-servers)))",
            cx
        )
        .matches("\"pylsp\"")
        .count(),
        0
    );
    assert_eq!(
        lisp(
            "(get (car (filter (fn (s) (= (get s :name) \"dartls\")) (lsp-servers))) :args)",
            cx
        ),
        r#"("language-server" "--protocol=lsp")"#
    );
    let dart = cx.update(|_, cx| crate::lsp_config::servers_for("dart", cx));
    assert_eq!(
        dart[0].settings,
        serde_json::json!({ "dart": { "lineLength": 100 } })
    );

    // A language can be highlighted with the grammar of one of med's,
    // named by the grammar or by a language read with it.
    lisp(
        r#"(deflanguage "jsonl" :extensions '("jsonl") :grammar "json")"#,
        cx,
    );
    lisp(
        r#"(deflanguage "vams" :extensions '("vams") :grammar "verilog")"#,
        cx,
    );
    cx.update(|_, cx| {
        let jsonl =
            crate::lsp_config::lang_for_path(std::path::Path::new("/p/a.jsonl"), cx).unwrap();
        assert_eq!((jsonl.name, jsonl.grammar), ("jsonl", "json"));
        let vams = crate::lsp_config::lang_for_path(std::path::Path::new("/p/a.vams"), cx).unwrap();
        assert_eq!(vams.grammar, "systemverilog");
        assert!(
            crate::syntax::Syntax::new(vams, &med_core::Buffer::new("module m; endmodule"))
                .is_some()
        );
    });
    assert!(
        eval_in(&ws, r#"(deflanguage "x" :grammar "nope")"#, cx)
            .contains("there is no grammar nope")
    );

    // A new server needs a command and languages; options are checked.
    for bad in [
        r#"(lsp-server "eslint")"#,
        r#"(lsp-server "eslint" :command "x")"#,
        r#"(lsp-server "rust-analyzer" :settings '(1 2))"#,
        r#"(lsp-server "rust-analyzer" :settings "{oops")"#,
        r#"(lsp-server "rust-analyzer" :colour "red")"#,
        r#"(deflanguage "x" :tab-width 0)"#,
    ] {
        assert!(
            cx.update(|_, cx| crate::script::eval(bad, cx)).is_err(),
            "{bad}"
        );
    }

    // Running the init file again starts from med's own.
    cx.update(|_, cx| crate::lsp_config::reset(cx));
    let dart = cx.update(|_, cx| crate::lsp_config::servers_for("dart", cx));
    assert!(dart.is_empty());
}

#[gpui::test]
fn the_input_method_composes_on_the_command_line(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler as _;
    let project = Project::new(&[("a.txt", "a\nb\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let editor = ws.read_with(cx, |ws, _| ws.active_editor().unwrap().clone());
    let cmdline = |cx: &mut VisualTestContext| {
        editor.read_with(cx, |e, _| e.vim.cmdline().map(|(_, t)| t.to_string()))
    };
    let marked = |cx: &mut VisualTestContext| {
        editor.update_in(cx, |e, window, cx| e.marked_text_range(window, cx))
    };

    cx.simulate_keystrokes(":");
    // A wide char already on the line: offsets are UTF-16 units, not bytes.
    editor.update_in(cx, |e, window, cx| {
        e.replace_text_in_range(None, "s/a/你", window, cx)
    });
    assert_eq!(cmdline(cx).as_deref(), Some("s/a/你"));

    // Composing shows on the line but is not on it yet.
    editor.update_in(cx, |e, window, cx| {
        e.replace_and_mark_text_in_range(None, "ㄏ", None, window, cx)
    });
    assert_eq!(cmdline(cx).as_deref(), Some("s/a/你"));
    assert_eq!(marked(cx), Some(5..6));
    let (selected, all) = editor.update_in(cx, |e, window, cx| {
        let selected = e.selected_text_range(false, window, cx).unwrap().range;
        let all = e.text_for_range(0..100, &mut None, window, cx);
        (selected, all)
    });
    assert_eq!(selected, 6..6);
    assert_eq!(all.as_deref(), Some("s/a/你ㄏ"));

    // The input method's window goes where the line's cursor is drawn, at
    // the bottom of the window, not where the buffer's cursor is.
    cx.run_until_parked();
    let (caret, at) = editor.update_in(cx, |e, window, cx| {
        let caret = e.cmdline_caret;
        let at = e.bounds_for_range(5..6, gpui::Bounds::default(), window, cx);
        (caret, at)
    });
    let caret = caret.expect("the status bar draws the line's cursor");
    assert_eq!(at, Some(caret));
    let buffer_cell = editor.read_with(cx, |e, _| e.cell_origin(0)).unwrap();
    assert!(caret.origin.y > buffer_cell.y, "{caret:?} {buffer_cell:?}");

    // Committed, it goes on the line, and runs with it.
    editor.update_in(cx, |e, window, cx| {
        e.replace_text_in_range(None, "好", window, cx)
    });
    assert_eq!(cmdline(cx).as_deref(), Some("s/a/你好"));
    assert_eq!(marked(cx), None);
    cx.simulate_keystrokes("enter");
    assert_eq!(text(&ws, cx), "你好\nb\n");

    // A composition left when the line closes is gone with it.
    cx.simulate_keystrokes(":");
    editor.update_in(cx, |e, window, cx| {
        e.replace_and_mark_text_in_range(None, "ㄋ", None, window, cx)
    });
    cx.simulate_keystrokes("escape");
    assert_eq!(mode(&ws, cx), Mode::Normal);
    assert_eq!(editor.read_with(cx, |e, _| e.cmdline_preedit.clone()), None);
    assert_eq!(marked(cx), None);
}

#[gpui::test]
fn a_program_bar_draws_the_command_lines_cursor(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler as _;
    let project = Project::new(&[("a.txt", "a\nb\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let editor = ws.read_with(cx, |ws, _| ws.active_editor().unwrap().clone());
    let height = cx.update(|window, _| f32::from(window.viewport_size().height));
    let seen = |cx: &mut VisualTestContext| {
        cx.simulate_click(point(px(300.), px(height - 13.)), Modifiers::none());
        cx.run_until_parked();
        lisp("seen", cx)
    };
    lisp("(def seen nil)", cx);
    lisp(
        r#"(defpanel 'bar :at 'status
             (fn (panel)
               (row :width 'full :height 26
                    :on-click (fn () (set! seen (list (get panel :cmdline-before)
                                                      (get panel :cmdline-after)
                                                      (get panel :cmdline-preedit))))
                 (row :width 200 (text (or (get panel :cmdline-before) "")))
                 (caret)
                 (text (or (get panel :cmdline-after) "") :grow true))))"#,
        cx,
    );
    cx.run_until_parked();

    // Closed, there is no line to be on either side of.
    assert_eq!(seen(cx), "(nil nil nil)");

    // The line on each side of its cursor.
    cx.simulate_keystrokes(":");
    cx.simulate_input("ab");
    cx.simulate_keystrokes("left");
    assert_eq!(seen(cx), r#"(":a" "b" nil)"#);

    // What is composed is the bar's to show, at the cursor.
    editor.update_in(cx, |e, window, cx| {
        e.replace_and_mark_text_in_range(None, "ㄏ", None, window, cx)
    });
    cx.run_until_parked();
    assert_eq!(seen(cx), r#"(":a" "b" "ㄏ")"#);

    // The input method's window goes where the bar put `(caret)`.
    let (caret, at) = editor.update_in(cx, |e, window, cx| {
        let caret = e.cmdline_caret;
        let at = e.bounds_for_range(2..3, gpui::Bounds::default(), window, cx);
        (caret, at)
    });
    let caret = caret.expect("the bar draws the line's cursor");
    assert_eq!(at, Some(caret));
    assert_eq!(f32::from(caret.origin.x), 200.);
    assert!(f32::from(caret.origin.y) >= height - 26., "{caret:?}");
    assert_eq!(f32::from(caret.size.width), 0.);

    // Done with the line, the caret is forgotten, and a `(caret)` drawn
    // with no line open does not bring it back.
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(editor.read_with(cx, |e, _| e.cmdline_caret), None);
}

#[gpui::test]
fn the_example_status_bar_draws_the_command_line(cx: &mut TestAppContext) {
    use crate::user_panel::At;
    use gpui::EntityInputHandler as _;
    let project = Project::new(&[("a.txt", "a\n")]);
    let (ws, cx) = open_with(&[STATUSLINE], &project, &["a.txt"], cx);
    let editor = ws.read_with(cx, |ws, _| ws.active_editor().unwrap().clone());
    cx.simulate_keystrokes(":");
    cx.simulate_input("ab");
    cx.simulate_keystrokes("left");
    editor.update_in(cx, |e, window, cx| {
        e.replace_and_mark_text_in_range(None, "ㄏ", None, window, cx)
    });
    cx.run_until_parked();
    // Its layout holds, so the bar is still the program's...
    let ws = workspace_id(cx);
    let bar = cx.update(|_, cx| cx.global::<UserPanels>().bar(At::Status, ws).cloned());
    assert_eq!(bar.as_deref(), Some("statusline"));
    // ...and it put the line's cursor where the input method can find it.
    let caret = editor.read_with(cx, |e, _| e.cmdline_caret);
    let height = cx.update(|window, _| f32::from(window.viewport_size().height));
    let caret = caret.expect("the example draws (caret)");
    assert!(f32::from(caret.origin.y) >= height - 26., "{caret:?}");
    assert!(f32::from(caret.origin.x) > 0., "{caret:?}");
}

/// Open a window on each of `projects`, one after the other, as
/// `open-project` does, with the tree loaded: each window's workspace and
/// a context to type in it.
fn open_projects(
    projects: &[&Project],
    list: PathBuf,
    cx: &mut TestAppContext,
) -> Vec<(Entity<Workspace>, VisualTestContext)> {
    cx.update(|cx| {
        crate::init(cx);
        let settings = cx.global_mut::<crate::Settings>();
        settings.lsp = false;
        settings.projects_file = Some(list);
        bind_example_keys(cx);
        crate::script::eval(&program(TREE), cx).unwrap();
    });
    for project in projects {
        cx.update(|cx| crate::open_project(project.0.clone(), cx));
        cx.run_until_parked();
    }
    let all = cx.update(|cx| crate::workspace::all(cx));
    all.into_iter()
        .map(|(window, workspace)| {
            let vcx = VisualTestContext::from_window(window, cx);
            (workspace.upgrade().unwrap(), vcx)
        })
        .collect()
}

#[gpui::test]
fn opens_each_project_in_a_window_of_its_own(cx: &mut TestAppContext) {
    let a = Project::new(&[("a.txt", "a\n")]);
    let b = Project::new(&[("b.txt", "b\n"), ("dir/c.txt", "c\n")]);
    let list = a.path(".state/projects");
    let mut windows = open_projects(&[&a, &b], list.clone(), cx);
    assert_eq!(windows.len(), 2);
    let root = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, _| ws.root().to_path_buf())
    };
    let (ws_b, mut vcx_b) = windows.pop().unwrap();
    let (ws_a, mut vcx_a) = windows.pop().unwrap();
    assert_eq!(root(&ws_a, &mut vcx_a), a.0);
    assert_eq!(root(&ws_b, &mut vcx_b), b.0);

    // The last opened first.
    let quoted = |project: &Project| format!("{:?}", project.0.display().to_string());
    assert_eq!(
        lisp("(recent-projects)", &mut vcx_a),
        format!("({} {})", quoted(&b), quoted(&a))
    );
    assert_eq!(crate::projects::read(&list), [b.0.clone(), a.0.clone()]);

    // A project with a window already is brought up, not opened again.
    lisp(&format!("(open-project {})", quoted(&a)), &mut vcx_a);
    vcx_a.run_until_parked();
    assert_eq!(vcx_a.update(|_, cx| crate::workspace::all(cx).len()), 2);
    let missing = vcx_a.update(|_, cx| crate::script::eval("(open-project \"/no/such/dir\")", cx));
    assert!(missing.is_err());
}

#[gpui::test]
fn each_window_has_a_tree_of_its_own(cx: &mut TestAppContext) {
    let a = Project::new(&[("a.txt", "a\n")]);
    let b = Project::new(&[("b.txt", "b\n"), ("dir/c.txt", "c\n")]);
    let state = Project::new(&[]);
    let mut windows = open_projects(&[&a, &b], state.path("projects"), cx);
    let (_, mut vcx_b) = windows.pop().unwrap();
    let (_, mut vcx_a) = windows.pop().unwrap();
    let names = |root: &Project, cx: &mut VisualTestContext| {
        let tree = format!("(tree-of {:?})", root.0.display().to_string());
        lisp(
            &format!("(map (fn (e) (get e :name)) (get {tree} :entries))"),
            cx,
        )
    };
    assert_eq!(names(&a, &mut vcx_a), r#"("a.txt")"#);
    assert_eq!(names(&b, &mut vcx_b), r#"("dir" "b.txt")"#);

    // Unfolding in one window leaves the other's tree as it was. The keys
    // go to a window once it is in front, as a click puts it.
    let front = |cx: &mut VisualTestContext| {
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
    };
    let ex = |line: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(":");
        cx.simulate_input(line);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
    };
    front(&mut vcx_b);
    ex("tree.first", &mut vcx_b);
    ex("tree.expand", &mut vcx_b);
    assert_eq!(names(&b, &mut vcx_b), r#"("dir" "c.txt" "b.txt")"#);
    // So do the panels it puts up.
    ex("eval (show-panel 'tree)", &mut vcx_b);
    assert!(shown("tree", &mut vcx_b));
    assert!(!shown("tree", &mut vcx_a));
    front(&mut vcx_a);
    ex("tree.refresh", &mut vcx_a);
    assert_eq!(names(&a, &mut vcx_a), r#"("a.txt")"#);
    assert_eq!(names(&b, &mut vcx_a), r#"("dir" "c.txt" "b.txt")"#);
}

#[gpui::test]
fn quitting_closes_one_window_or_all(cx: &mut TestAppContext) {
    let a = Project::new(&[("a.txt", "a\n")]);
    let b = Project::new(&[("b.txt", "b\n")]);
    let mut windows = open_projects(&[&a, &b], a.path(".state/projects"), cx);
    let (ws_b, mut vcx_b) = windows.pop().unwrap();
    let (_, mut vcx_a) = windows.pop().unwrap();
    let count = |cx: &mut VisualTestContext| cx.update(|_, cx| crate::workspace::all(cx).len());

    // Unsaved work in any window keeps quitting med (cmd-q) from quitting.
    vcx_b.simulate_keystrokes("i x escape");
    vcx_a.simulate_keystrokes(":");
    vcx_a.simulate_input("workspace.quit_all");
    vcx_a.simulate_keystrokes("enter");
    vcx_a.run_until_parked();
    assert_eq!(count(&mut vcx_a), 2);
    let message = ws_b.read_with(&vcx_b, |ws, _| ws.message.clone().unwrap_or_default());
    assert!(message.contains("Unsaved"), "{message}");
    vcx_b.update(|_, cx| ws_b.update(cx, |ws, _| ws.message = None));

    // :qa closes that window, and only that one: the other's unsaved work
    // is none of its business.
    vcx_a.simulate_keystrokes(": q a enter");
    vcx_a.run_until_parked();
    assert_eq!(count(&mut vcx_b), 1);
    assert_eq!(cx.windows().len(), 1);

    // Its own unsaved work keeps it open, unless :qa!.
    vcx_b.simulate_keystrokes(": q a enter");
    vcx_b.run_until_parked();
    assert_eq!(cx.windows().len(), 1);
    let message = ws_b.read_with(&vcx_b, |ws, _| ws.message.clone().unwrap_or_default());
    assert!(message.contains("Unsaved"), "{message}");
}

#[gpui::test]
fn quit_on_the_last_tab_closes_one_window(cx: &mut TestAppContext) {
    let a = Project::new(&[("a.txt", "a\n")]);
    let b = Project::new(&[("b.txt", "b\n")]);
    let mut windows = open_projects(&[&a, &b], a.path(".state/projects"), cx);
    let (_, mut vcx_b) = windows.pop().unwrap();
    let (_, mut vcx_a) = windows.pop().unwrap();
    let count = |cx: &mut VisualTestContext| cx.update(|_, cx| crate::workspace::all(cx).len());

    // :q on the last tab closes that window, and only that one.
    vcx_a.simulate_keystrokes(": q enter");
    vcx_a.run_until_parked();
    assert_eq!(count(&mut vcx_b), 1);
    assert_eq!(cx.windows().len(), 1);
}

/// The empty tab, at the start and after the last one is closed, asks for
/// a command once a key: heard twice, a toggle undid itself.
#[gpui::test]
fn the_empty_tab_runs_a_command_once(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n")]);
    let count = r#"
        (def presses 0)
        (defcommand "test.count" "Count" (fn () (set! presses (+ presses 1))))
        (bind 'normal "<Space>z" "test.count")"#;
    let (_, cx) = open_with(&[count], &project, &[], cx);
    cx.simulate_keystrokes("space z");
    assert_eq!(lisp("presses", cx), "1");
    // The last tab closed, an empty one in its place.
    cx.simulate_keystrokes(": b d enter space z");
    assert_eq!(lisp("presses", cx), "2");
    cx.simulate_keystrokes(": e space a . t x t enter : b d enter space z");
    assert_eq!(lisp("presses", cx), "3");
}

/// The window's own title bar names the project's directory, and a click
/// on it lists the other projects, to switch to one; so does the example's.
#[gpui::test]
fn a_click_on_the_title_switches_project(cx: &mut TestAppContext) {
    let a = Project::new(&[("a.txt", "a\n")]);
    let b = Project::new(&[("b.txt", "b\n")]);
    let state = Project::new(&[]);
    let mut windows = open_projects(&[&b, &a], state.path("projects"), cx);
    let (ws_a, mut vcx) = windows.pop().unwrap();
    let cx = &mut vcx;
    cx.update(|window, _| window.activate_window());
    assert_eq!(ws_a.read_with(cx, |ws, _| ws.root().to_path_buf()), a.0);
    let directory = ws_a.read_with(cx, |ws, _| ws.directory());
    assert!(directory.ends_with(&*a.0.file_name().unwrap().to_string_lossy()));
    lisp(&program(PICKER), cx);
    assert!(!shown("picker", cx));

    // The middle of the bar, where the directory is.
    let width = cx.update(|window, _| f32::from(window.viewport_size().width));
    cx.simulate_click(point(px(width / 2.), px(TITLE / 2.)), Modifiers::none());
    assert!(wait_for(cx, |cx| shown("picker", cx)));
    assert_eq!(lisp("(picker-source-name)", cx), "projects");
    let quoted = format!("{:?}", b.0.display().to_string());
    assert_eq!(
        lisp("(map (fn (item) (get item :project)) (picker-items))", cx),
        format!("({quoted})")
    );
    lisp("(hide-panel 'picker)", cx);

    // The example's bar has the directory at the right, as `:directory`.
    let vars = ws_a.read_with(cx, |ws, cx| ws.bar_vars(cx));
    let (_, value) = vars.iter().find(|(name, _)| *name == "directory").unwrap();
    assert_eq!(value.to_string(), format!("{directory:?}"));
    lisp(&program(TITLEBAR), cx);
    cx.run_until_parked();
    assert!(!shown("picker", cx));
    cx.simulate_click(point(px(width - 30.), px(TITLE / 2.)), Modifiers::none());
    assert!(wait_for(cx, |cx| shown("picker", cx)));
    assert_eq!(lisp("(picker-source-name)", cx), "projects");
}

#[test]
fn git_marks_say_what_each_line_is() {
    use crate::editor::{GitMarks, git_marks};
    use med_git::Hunk;
    use med_git::HunkKind::*;
    let hunk = |kind, lines| Hunk {
        kind,
        lines,
        old: 0..0,
    };
    // Lines 0..=5; taken out before 0 and after 5, 1 and 2 added, 4
    // changed.
    let hunks = [
        hunk(Deleted, 0..0),
        hunk(Added, 1..3),
        hunk(Modified, 4..5),
        hunk(Deleted, 6..6),
    ];
    let marks = |line| git_marks(&hunks, line, 5);
    let at = |line, deleted_above, deleted_below| GitMarks {
        line,
        deleted_above,
        deleted_below,
    };
    assert_eq!(marks(0), at(None, true, false));
    assert_eq!(marks(1), at(Some(Added), false, false));
    assert_eq!(marks(2), at(Some(Added), false, false));
    assert_eq!(marks(3), at(None, false, false));
    assert_eq!(marks(4), at(Some(Modified), false, false));
    assert_eq!(marks(5), at(None, false, true));
    assert_eq!(git_marks(&[], 0, 0), GitMarks::default());
}

/// In a file, the change from HEAD at the cursor is shown in a popup,
/// staged, or put back as it was.
#[gpui::test]
fn shows_stages_and_puts_back_a_change_in_a_file(cx: &mut TestAppContext) {
    let long: String = (1..=20).map(|n| format!("line {n}\n")).collect();
    let project = Project::new(&[("a.txt", long.as_str())]);
    project.git_init();
    project.git(&["add", "-A"]);
    project.git(&["commit", "-q", "-m", "first"]);
    let both = long
        .replace("line 2\n", "line TWO\n")
        .replace("line 19\n", "line NINETEEN\n");
    fs::write(project.path("a.txt"), &both).unwrap();
    let staged = || {
        let out = Command::new("git")
            .arg("-C")
            .arg(&project.0)
            .args(["show", ":a.txt"])
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap()
    };
    let (ws, cx) = open_with(
        &[GIT, NO_SIDE, "(set-option 'git-gutter true)"],
        &project,
        &["a.txt"],
        cx,
    );
    let settle = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
    };
    settle(cx);

    // What the marks show, for programs.
    assert_eq!(
        eval_here(&ws, "(buffer-hunks)", cx),
        "((:kind modified :from 2 :to 3 :old-text \"line 2\\n\") \
         (:kind modified :from 19 :to 20 :old-text \"line 19\\n\"))"
    );
    assert_eq!(eval_here(&ws, "(buffer-hunk 5)", cx), "nil");
    assert_eq!(eval_here(&ws, "(get (buffer-hunk 19) :from)", cx), "19");

    // space h p shows it; s there stages it and no other.
    eval_here(&ws, "(set-cursor 2 1)", cx);
    cx.simulate_keystrokes("space h p");
    assert_eq!(eval_here(&ws, "(panel-shown? 'git-hunk)", cx), "true");
    // What it draws, as it is drawn: a layout may only describe.
    let drawn = cx.update(|_, cx| {
        let vars = crate::panel::Vars::default().set("focused", true);
        crate::panel::layout("git-hunk", vars, cx).map(|_| ())
    });
    assert!(drawn.is_ok(), "{drawn:?}");
    assert_eq!(
        eval_here(&ws, "(get git-hunk-shown :new)", cx),
        "(\"line TWO\")"
    );
    cx.simulate_keystrokes("s");
    assert!(wait_for(cx, |_| staged() == long.replace("line 2\n", "line TWO\n")));
    assert_eq!(eval_here(&ws, "(panel-shown? 'git-hunk)", cx), "false");

    // space h r puts it back as at HEAD, and u undoes that.
    eval_here(&ws, "(set-cursor 19 1)", cx);
    cx.simulate_keystrokes("space h r");
    assert_eq!(eval_here(&ws, "(buffer-line 19)", cx), "\"line 19\"");
    assert_eq!(eval_here(&ws, "(modified?)", cx), "true");
    cx.simulate_keystrokes("u");
    assert_eq!(eval_here(&ws, "(buffer-line 19)", cx), "\"line NINETEEN\"");
    // From the popup too, the keys back in the file after.
    settle(cx);
    cx.simulate_keystrokes("space h p r");
    assert_eq!(eval_here(&ws, "(buffer-line 19)", cx), "\"line 19\"");
    assert_eq!(eval_here(&ws, "(panel-shown? 'git-hunk)", cx), "false");
    cx.simulate_keystrokes("u");
    assert_eq!(eval_here(&ws, "(buffer-line 19)", cx), "\"line NINETEEN\"");

    // Lines taken out come back where they were.
    eval_here(&ws, "(set-cursor 10 1)", cx);
    cx.simulate_keystrokes("d d");
    settle(cx);
    assert_eq!(
        eval_here(&ws, "(get (buffer-hunk 10) :kind)", cx),
        "deleted"
    );
    cx.simulate_keystrokes("space h r");
    assert_eq!(eval_here(&ws, "(buffer-line 10)", cx), "\"line 10\"");
    assert_eq!(eval_here(&ws, "(buffer-line 11)", cx), "\"line 11\"");

    // With the file not written, it asks to write it first: what is
    // staged is what was typed. Asked straight after, the change is of
    // the text as it is, not as it was a moment ago.
    eval_here(&ws, "(edit '(19 6) '(19 14) \"19 and more\")", cx);
    assert_eq!(
        eval_here(&ws, "(get (buffer-hunk 19) :old-text)", cx),
        "\"line 19\\n\""
    );
    eval_here(&ws, "(set-cursor 19 1)", cx);
    cx.simulate_keystrokes("space h s");
    assert_eq!(eval_here(&ws, "(panel-shown? 'git-confirm)", cx), "true");
    cx.simulate_keystrokes("y");
    let typed = both.replace("line NINETEEN\n", "line 19 and more\n");
    assert!(wait_for(cx, |_| staged() == typed), "{}", staged());
    assert_eq!(eval_here(&ws, "(modified?)", cx), "false");

    // Nothing here, nothing done.
    settle(cx);
    eval_here(&ws, "(set-cursor 5 1)", cx);
    cx.simulate_keystrokes("space h r");
    assert_eq!(eval_here(&ws, "(buffer-line 5)", cx), "\"line 5\"");

    // A click on the mark beside a line shows its change; the keys go back
    // to the file once the popup is put away.
    let editor = ws.read_with(cx, |ws, _| ws.active_editor().unwrap().clone());
    let line = editor.read_with(cx, |e, _| e.buf.line_start(18));
    let cell = editor
        .read_with(cx, |e, _| e.cell_origin(line))
        .expect("on screen");
    cx.simulate_click(point(cell.x - px(3.), cell.y + px(4.)), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(cursor(&ws, cx).0, 19);
    assert_eq!(eval_here(&ws, "(panel-shown? 'git-hunk)", cx), "true");
    cx.simulate_keystrokes("r");
    assert_eq!(eval_here(&ws, "(buffer-line 19)", cx), "\"line 19\"");
    cx.simulate_keystrokes("u");
    assert_eq!(
        eval_here(&ws, "(buffer-line 19)", cx),
        "\"line 19 and more\""
    );
    cx.simulate_keystrokes("j");
    assert_eq!(cursor(&ws, cx).0, 20);
    // Not on the mark, a click puts the cursor there and no more.
    let line = editor.read_with(cx, |e, _| e.buf.line_start(1));
    let cell = editor
        .read_with(cx, |e, _| e.cell_origin(line))
        .expect("on screen");
    cx.simulate_click(point(cell.x + px(2.), cell.y + px(4.)), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(cursor(&ws, cx), (2, 1));
    assert_eq!(eval_here(&ws, "(panel-shown? 'git-hunk)", cx), "false");
}

#[gpui::test]
fn the_gutter_marks_what_changed_from_head(cx: &mut TestAppContext) {
    use med_git::HunkKind::*;
    let project = Project::new(&[("a.txt", "one\ntwo\nthree\nfour\n")]);
    project.git_init();
    project.git(&["add", "-A"]);
    project.git(&["commit", "-q", "-m", "first"]);
    let (ws, cx) = open_with(&["(set-option 'git-gutter true)"], &project, &["a.txt"], cx);
    let hunks = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
        ws.read_with(cx, |ws, cx| {
            let editor = ws.active_editor().unwrap().read(cx);
            let hunks = editor.git_hunks().iter();
            hunks.map(|h| (h.kind, h.lines.clone())).collect::<Vec<_>>()
        })
    };
    assert_eq!(hunks(&ws, cx), []);
    cx.simulate_keystrokes("j d d");
    assert_eq!(hunks(&ws, cx), [(Deleted, 1..1)]);
    cx.simulate_keystrokes("c c");
    cx.simulate_input("TWO");
    cx.simulate_keystrokes("escape");
    assert_eq!(hunks(&ws, cx), [(Modified, 1..2)]);
    cx.simulate_keystrokes("G o");
    cx.simulate_input("five");
    cx.simulate_keystrokes("escape");
    assert_eq!(hunks(&ws, cx), [(Modified, 1..2), (Added, 3..4)]);

    // ]h and [h go from one to the next, around the ends.
    cx.simulate_keystrokes("g g ] h");
    assert_eq!(cursor(&ws, cx), (2, 1));
    cx.simulate_keystrokes("] h");
    assert_eq!(cursor(&ws, cx), (4, 1));
    cx.simulate_keystrokes("] h");
    assert_eq!(cursor(&ws, cx), (2, 1));
    cx.simulate_keystrokes("[ h");
    assert_eq!(cursor(&ws, cx), (4, 1));
    cx.simulate_keystrokes("[ h");
    assert_eq!(cursor(&ws, cx), (2, 1));

    // Committed, the text is as at HEAD once that is read again.
    cx.simulate_keystrokes("space w");
    project.git(&["commit", "-q", "-am", "second"]);
    assert_eq!(hunks(&ws, cx).len(), 2);
    eval_in(&ws, "(run \"workspace.sync\")", cx);
    assert_eq!(hunks(&ws, cx), []);

    // Off, for this tab: nothing more is worked out.
    eval_in(&ws, "(set-buffer-option 'git-gutter false)", cx);
    cx.simulate_keystrokes("g g d d");
    assert_eq!(hunks(&ws, cx), []);
    eval_in(&ws, "(reset-buffer-option 'git-gutter)", cx);
    assert_eq!(hunks(&ws, cx), [(Deleted, 0..0)]);
}

#[gpui::test]
fn hunk_jumps_land_on_the_text_and_say_where(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.rs", "fn f() {\n    one();\n}\n// end\n")]);
    project.git_init();
    project.git(&["add", "-A"]);
    project.git(&["commit", "-q", "-m", "first"]);
    let (ws, cx) = open_with(&["(set-option 'git-gutter true)"], &project, &["a.rs"], cx);
    cx.simulate_keystrokes("j c c");
    // cc keeps the indent.
    cx.simulate_input("two();");
    cx.simulate_keystrokes("escape G d d g g");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
    cx.simulate_keystrokes("] h");
    assert_eq!(cursor(&ws, cx), (2, 5));
    cx.simulate_keystrokes("] h");
    // The last line taken out: marked, and gone to, on the last there is.
    assert_eq!(cursor(&ws, cx), (3, 1));
    assert_eq!(message(&ws, cx), "Change 2 of 2");
}

#[gpui::test]
fn a_file_git_does_not_have_has_no_marks(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n")]);
    project.git_init();
    let (ws, cx) = open_with(&["(set-option 'git-gutter true)"], &project, &["a.txt"], cx);
    cx.simulate_keystrokes("o");
    cx.simulate_input("two");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
    ws.read_with(cx, |ws, cx| {
        assert!(ws.active_editor().unwrap().read(cx).git_hunks().is_empty());
    });
}

/// What `med +3 a.rs`, `med a.rs:3:2` and `-c` do once the window is up.
#[gpui::test]
fn the_command_line_places_the_cursor_and_runs_commands(cx: &mut TestAppContext) {
    use crate::cli::FileArg;
    let project = Project::new(&[
        ("a.rs", "one\ntwo\nthree\nfour\n"),
        ("b.rs", "1\n2\n3\n4\n"),
    ]);
    let (ws, cx) = open_window(false, &[], &project, &["a.rs", "b.rs"], cx);
    let files = [
        FileArg {
            path: project.path("a.rs"),
            line: Some(3),
            column: Some(2),
        },
        FileArg {
            path: project.path("b.rs"),
            line: Some(4),
            column: None,
        },
    ];
    ws.update_in(cx, |ws, window, cx| {
        ws.start(&files, Vec::new(), window, cx)
    });
    cx.run_until_parked();
    // The first file stays in front.
    assert_eq!(active_file(&ws, cx), Some(project.path("a.rs")));
    assert_eq!(cursor(&ws, cx), (3, 2));

    // In order: `:e` is the workspace's, done after the editor is, and
    // still before the line after it.
    let commands = ["e b.rs", ":2", "bogus"].map(String::from).to_vec();
    ws.update_in(cx, |ws, window, cx| ws.start(&[], commands, window, cx));
    cx.run_until_parked();
    assert_eq!(active_file(&ws, cx), Some(project.path("b.rs")));
    assert_eq!(cursor(&ws, cx), (2, 1));
    let said = ws.read_with(cx, |ws, _| ws.message.clone()).unwrap();
    assert!(said.contains("bogus"), "{said}");
}

/// What a `med` started later sends opens in the window of its project,
/// or of a project its files are in, or else in a window of its own.
#[gpui::test]
fn files_sent_by_another_med_open_in_their_project(cx: &mut TestAppContext) {
    use crate::cli::{FileArg, Start};
    let a = Project::new(&[
        ("a.txt", "one\ntwo\nthree\n"),
        ("b.txt", "b\n"),
        ("sub/c.txt", "c\n"),
    ]);
    let other = Project::new(&[("d.txt", "d\n")]);
    let mut windows = open_projects(&[&a], a.path(".state/projects"), cx);
    let (ws, mut vcx) = windows.pop().unwrap();
    let vcx = &mut vcx;
    let file = |path: PathBuf, line: Option<usize>| FileArg {
        path,
        line,
        column: None,
    };
    // As the socket's thread hands it on: not inside a window.
    let send = |start: Start, cx: &mut TestAppContext, vcx: &mut VisualTestContext| {
        let opened = cx.update(|cx| crate::open_request(start, false, cx));
        vcx.run_until_parked();
        opened.map(|closed| assert!(closed.is_none()))
    };
    let count = |vcx: &mut VisualTestContext| vcx.update(|_, cx| crate::workspace::all(cx).len());

    // Its own project: in its window, the first file in front, at the
    // line given, and its commands run.
    let start = Start {
        root: a.0.clone(),
        files: vec![file(a.path("a.txt"), Some(2)), file(a.path("b.txt"), None)],
        commands: vec!["d".to_string()],
        stdin: None,
    };
    assert_eq!(send(start, cx, vcx), Ok(()));
    assert_eq!(count(vcx), 1);
    assert_eq!(active_file(&ws, vcx), Some(a.path("a.txt")));
    assert_eq!(text(&ws, vcx), "one\nthree\n");
    let tabs = ws.read_with(vcx, |ws, _| ws.tabs().len());

    // A file in it, though from a directory in it: the same window.
    let start = Start {
        root: a.path("sub"),
        files: vec![file(a.path("sub/c.txt"), None)],
        commands: Vec::new(),
        stdin: None,
    };
    assert_eq!(send(start, cx, vcx), Ok(()));
    assert_eq!(count(vcx), 1);
    assert_eq!(active_file(&ws, vcx), Some(a.path("sub/c.txt")));
    assert_eq!(ws.read_with(vcx, |ws, _| ws.tabs().len()), tabs + 1);

    // Another project: a window of its own.
    let start = Start {
        root: other.0.clone(),
        files: Vec::new(),
        commands: Vec::new(),
        stdin: None,
    };
    assert_eq!(send(start, cx, vcx), Ok(()));
    assert_eq!(count(vcx), 2);

    // A project inside another: a window of its own, and the one its
    // files open in, unless the outer one is named.
    let start = Start {
        root: a.path("sub"),
        files: Vec::new(),
        commands: Vec::new(),
        stdin: None,
    };
    assert_eq!(send(start, cx, vcx), Ok(()));
    assert_eq!(count(vcx), 3);
    let in_a = |vcx: &mut VisualTestContext| ws.read_with(vcx, |ws, _| ws.tabs().len());
    let tabs = in_a(vcx);
    let start = Start {
        root: other.path("elsewhere"),
        files: vec![file(a.path("sub/c.txt"), None)],
        commands: Vec::new(),
        stdin: None,
    };
    assert_eq!(send(start, cx, vcx), Ok(()));
    assert_eq!(count(vcx), 3);
    let inner = vcx.update(|_, cx| {
        crate::workspace::all(cx)
            .into_iter()
            .filter_map(|(_, workspace)| workspace.upgrade())
            .find(|workspace| workspace.read(cx).root() == a.path("sub"))
            .unwrap()
    });
    assert_eq!(active_file(&inner, vcx), Some(a.path("sub/c.txt")));
    assert_eq!(in_a(vcx), tabs);
}

/// `med -w`: told once the files it sent are closed, or with none, the
/// window; not before.
#[gpui::test]
fn a_med_waiting_is_told_once_what_it_opened_is_closed(cx: &mut TestAppContext) {
    use crate::cli::{FileArg, Start};
    let a = Project::new(&[("a.txt", "a\n"), ("b.txt", "b\n"), ("c.txt", "c\n")]);
    let other = Project::new(&[("d.txt", "d\n")]);
    let mut windows = open_projects(&[&a], a.path(".state/projects"), cx);
    let (ws, mut vcx) = windows.pop().unwrap();
    let vcx = &mut vcx;
    let start = |project: &Project, files: &[&str], commands: &[&str]| Start {
        root: project.0.clone(),
        files: files
            .iter()
            .map(|name| FileArg {
                path: project.path(name),
                line: None,
                column: None,
            })
            .collect(),
        commands: commands.iter().map(|command| command.to_string()).collect(),
        stdin: None,
    };
    let send = |start: Start, cx: &mut TestAppContext, vcx: &mut VisualTestContext| {
        let closed = cx.update(|cx| crate::open_request(start, true, cx));
        vcx.run_until_parked();
        closed.unwrap().unwrap()
    };

    let mut closed = send(start(&a, &["a.txt", "b.txt"], &[]), cx, vcx);
    assert_eq!(closed.try_recv(), Ok(None));
    // One of them closed: the other is still open.
    assert_eq!(active_file(&ws, vcx), Some(a.path("a.txt")));
    run_line(&ws, "workspace.close_tab", vcx);
    assert_eq!(closed.try_recv(), Ok(None));
    ws.update_in(vcx, |ws, window, cx| {
        ws.open_path(&a.path("b.txt"), window, cx);
    });
    run_line(&ws, "workspace.close_tab", vcx);
    assert_eq!(closed.try_recv(), Ok(Some(())));

    // Closed by its own commands, as `med -w file -c wq`.
    let mut closed = send(start(&a, &["b.txt"], &["q"]), cx, vcx);
    assert_eq!(closed.try_recv(), Ok(Some(())));

    // No file named: until the window is closed.
    let mut closed = send(start(&other, &[], &[]), cx, vcx);
    assert_eq!(closed.try_recv(), Ok(None));
    let theirs = vcx.update(|_, cx| {
        crate::workspace::all(cx)
            .into_iter()
            .filter_map(|(_, workspace)| workspace.upgrade())
            .find(|workspace| workspace.read(cx).root() == other.0)
            .unwrap()
    });
    let mut theirs_cx = {
        let window = vcx.update(|_, cx| {
            crate::workspace::all(cx)
                .into_iter()
                .find(|(_, workspace)| workspace.upgrade().as_ref() == Some(&theirs))
                .unwrap()
                .0
        });
        VisualTestContext::from_window(window, cx)
    };
    run_line(&theirs, "workspace.close_tab", &mut theirs_cx);
    assert_eq!(closed.try_recv(), Ok(None));
    run_line(&theirs, "workspace.quit_window!", &mut theirs_cx);
    assert_eq!(closed.try_recv(), Ok(Some(())));
}

/// `med -`: what was read from stdin opens in a tab of no file, shown,
/// with nothing of the project's session; `-c` runs in it, it is unsaved
/// once edited, `:w name` makes it a file, and `-w` waits until it is
/// closed.
#[gpui::test]
fn what_med_read_from_stdin_opens_in_a_tab_of_no_file(cx: &mut TestAppContext) {
    use crate::cli::{FileArg, Start};
    let a = Project::new(&[("a.txt", "a\n"), ("b.txt", "b\n"), ("c.txt", "c\n")]);
    let other = Project::new(&[("d.txt", "d\n")]);
    let windows = open_projects(&[&a, &other], a.path(".state/projects"), cx);
    let mut windows = windows
        .into_iter()
        .partition::<Vec<_>, _>(|(ws, vcx)| ws.read_with(vcx, |ws, _| ws.root() == a.0));
    let (ws, mut vcx) = windows.0.pop().unwrap();
    let (theirs, mut theirs_cx) = windows.1.pop().unwrap();
    let vcx = &mut vcx;
    let start = |project: &Project, files: &[&str], commands: &[&str], stdin: &str| Start {
        root: project.0.clone(),
        files: files
            .iter()
            .map(|name| FileArg {
                path: project.path(name),
                line: None,
                column: None,
            })
            .collect(),
        commands: commands.iter().map(|command| command.to_string()).collect(),
        stdin: Some(stdin.to_string()),
    };
    let send = |start: Start, wait: bool, cx: &mut TestAppContext, vcx: &mut VisualTestContext| {
        let closed = cx.update(|cx| crate::open_request(start, wait, cx));
        vcx.run_until_parked();
        closed.unwrap()
    };
    let ex = |line: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(":");
        cx.simulate_input(line);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
    };
    let count = |vcx: &mut VisualTestContext| vcx.update(|_, cx| crate::workspace::all(cx).len());

    // In the project's window, shown; its commands run in it.
    ws.update_in(vcx, |ws, window, cx| {
        ws.open_path(&a.path("a.txt"), window, cx)
    });
    let mut closed = send(start(&a, &[], &["d"], "one\r\ntwo\n"), true, cx, vcx).unwrap();
    assert_eq!(count(vcx), 2);
    assert_eq!(tab_titles(&ws, vcx), ["a.txt", "[No Name]"]);
    assert_eq!(active_file(&ws, vcx), None);
    assert_eq!(text(&ws, vcx), "two\n");
    assert_eq!(closed.try_recv(), Ok(None));
    // Edited, it is not closed unwritten; with no name, not written.
    assert!(dirty(&ws, vcx));
    ex("q", vcx);
    assert!(
        message(&ws, vcx).contains("No write"),
        "{}",
        message(&ws, vcx)
    );
    ex("wq", vcx);
    assert!(
        message(&ws, vcx).contains("No file name"),
        "{}",
        message(&ws, vcx)
    );
    assert_eq!(tab_titles(&ws, vcx), ["a.txt", "[No Name]"]);
    assert_eq!(closed.try_recv(), Ok(None));
    // Written under a name, as it was read: a file from then on, its tab
    // still waited on.
    ex("w piped.txt", vcx);
    assert_eq!(fs::read_to_string(a.path("piped.txt")).unwrap(), "two\r\n");
    assert_eq!(active_file(&ws, vcx), Some(a.path("piped.txt")));
    assert_eq!(closed.try_recv(), Ok(None));
    ex("q", vcx);
    assert_eq!(closed.try_recv(), Ok(Some(())));
    assert_eq!(tab_titles(&ws, vcx), ["a.txt"]);

    // After the files named, shown.
    send(start(&a, &["b.txt", "c.txt"], &[], "x\n"), false, cx, vcx);
    assert_eq!(
        tab_titles(&ws, vcx),
        ["a.txt", "b.txt", "c.txt", "[No Name]"]
    );
    assert_eq!(text(&ws, vcx), "x\n");
    // Nothing read is a tab too, which the next file opened replaces.
    send(start(&a, &[], &[], ""), false, cx, vcx);
    let blank = ["a.txt", "b.txt", "c.txt", "[No Name]", "[No Name]"];
    assert_eq!(tab_titles(&ws, vcx), blank);
    ws.update_in(vcx, |ws, window, cx| {
        ws.open_path(&a.path("new.txt"), window, cx)
    });
    let replaced = ["a.txt", "b.txt", "c.txt", "[No Name]", "new.txt"];
    assert_eq!(tab_titles(&ws, vcx), replaced);

    // A new window: with what was read, and none of the session.
    theirs.update_in(&mut theirs_cx, |ws, window, cx| {
        ws.open_path(&other.path("d.txt"), window, cx)
    });
    cx.update(|cx| {
        cx.global_mut::<crate::Settings>().session_dir = Some(other.path(".state/sessions"));
    });
    run_line(&theirs, "workspace.save_session", &mut theirs_cx);
    run_line(&theirs, "workspace.quit_window!", &mut theirs_cx);
    assert_eq!(count(vcx), 1);
    send(start(&other, &[], &[], "read\n"), false, cx, vcx);
    assert_eq!(count(vcx), 2);
    let theirs = vcx.update(|_, cx| {
        crate::workspace::all(cx)
            .into_iter()
            .filter_map(|(_, workspace)| workspace.upgrade())
            .find(|workspace| workspace.read(cx).root() == other.0)
            .unwrap()
    });
    assert_eq!(tab_titles(&theirs, vcx), ["[No Name]"]);
    assert_eq!(text(&theirs, vcx), "read\n");
}

#[gpui::test]
fn shows_what_a_macro_comes_to_in_a_tab_of_rust(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let asked_from = ws.read_with(cx, |ws, _| ws.active_editor().cloned().unwrap());
    let show = |code: &str, cx: &mut VisualTestContext| {
        asked_from.update(cx, |_, cx| {
            cx.emit(crate::editor::EditorEvent::Show {
                name: crate::editor::MACRO_EXPANSION,
                text: code.to_string(),
                language: Some("rust"),
            })
        });
        cx.run_until_parked();
    };
    let shown = |cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            let editor = ws.active_editor().unwrap().read(cx);
            let tab = editor
                .scratch
                .as_ref()
                .map(|scratch| scratch.name.to_string());
            (ws.tabs().len(), tab, editor.language_name())
        })
    };

    // A tab of its own, read as Rust though it is no file.
    show("fn made() {}\n", cx);
    assert_eq!(text(&ws, cx), "fn made() {}\n");
    assert_eq!(shown(cx), (2, Some("macro expansion".into()), "rust"));

    // The next macro asked about takes the tab over.
    show("fn other() {}\n", cx);
    assert_eq!(text(&ws, cx), "fn other() {}\n");
    assert_eq!(shown(cx), (2, Some("macro expansion".into()), "rust"));
}

#[gpui::test]
fn a_rule_for_rust_analyzer_is_typed_after_ssr(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\ntwo\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let line = |cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            let editor = ws.active_editor().unwrap().read(cx);
            editor.vim.cmdline().map(|(_, text)| text.to_string())
        })
    };

    // The key opens the `:` line for a rule: for the selection, when
    // there is one.
    cx.simulate_keystrokes("space c s");
    assert_eq!(line(cx).as_deref(), Some("ssr "));
    cx.simulate_keystrokes("escape shift-v space c s");
    assert_eq!(line(cx).as_deref(), Some("ssr! "));
    cx.simulate_keystrokes("escape");

    // The rule goes to the command whole, which here has no server.
    for rule in ["ssr foo($a) ==>> bar($a)", "ssr! foo($a) ==>> bar($a)"] {
        cx.simulate_keystrokes(":");
        cx.simulate_input(rule);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(message(&ws, cx), "No rust-analyzer serves this file");
    }
}

#[gpui::test]
fn writing_does_not_go_over_a_change_made_on_disk(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n"), ("b.txt", "b\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let ex = |line: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(":");
        cx.simulate_input(line);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
    };
    // Another program writes the file: later, as times on disk can be
    // too coarse to tell the writes apart.
    let elsewhere = |name: &str, text: &str, secs: u64| {
        let path = project.path(name);
        fs::write(&path, text).unwrap();
        let later = std::time::SystemTime::now() + Duration::from_secs(secs);
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(later)
            .unwrap();
    };
    let type_line = |line: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes("shift-g o");
        cx.simulate_input(line);
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
    };
    let forget_message = |cx: &mut VisualTestContext| ws.update(cx, |ws, _| ws.message = None);

    // Changed on disk and here: `:w` refuses, and the file is as it was.
    elsewhere("a.txt", "disk\n", 10);
    type_line("here", cx);
    ex("w", cx);
    assert_eq!(
        message(&ws, cx),
        "a.txt changed on disk since it was read (`:w!` to write over it, `:e!` to take the file's)"
    );
    assert_eq!(project.read("a.txt"), "disk\n");
    assert!(dirty(&ws, cx));
    assert_eq!(text(&ws, cx), "one\nhere\n");

    // Looking at the disk says so, once for each change.
    forget_message(cx);
    ex("workspace.sync", cx);
    assert_eq!(
        message(&ws, cx),
        "a.txt changed on disk, and has changes here too"
    );
    forget_message(cx);
    ex("workspace.sync", cx);
    assert_eq!(message(&ws, cx), "");
    assert_eq!(text(&ws, cx), "one\nhere\n");

    // `:wa` does not write it either, and says which.
    ex("wa", cx);
    assert!(
        message(&ws, cx).starts_with("0 file(s) written, 1 not: a.txt changed on disk"),
        "{}",
        message(&ws, cx)
    );
    assert_eq!(project.read("a.txt"), "disk\n");

    // `:w!` writes over it.
    ex("w!", cx);
    assert_eq!(project.read("a.txt"), "one\nhere\n");
    assert!(!dirty(&ws, cx));
    forget_message(cx);
    ex("workspace.sync", cx);
    assert_eq!(message(&ws, cx), "");

    // `:e!` takes the file's, and `u` gives the changes back.
    type_line("again", cx);
    elsewhere("a.txt", "disk again\n", 20);
    ex("e!", cx);
    assert_eq!(message(&ws, cx), "\"a.txt\" 1L read");
    assert_eq!(text(&ws, cx), "disk again\n");
    assert!(!dirty(&ws, cx));
    cx.simulate_keystrokes("u");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "one\nhere\nagain\n");
    assert!(dirty(&ws, cx));
    // What was read is what `:w` goes over, without a word.
    ex("w", cx);
    assert_eq!(project.read("a.txt"), "one\nhere\nagain\n");

    // A file deleted since: `:w` refuses, `:w!` writes it again.
    ex("e b.txt", cx);
    type_line("more", cx);
    fs::remove_file(project.path("b.txt")).unwrap();
    ex("w", cx);
    assert_eq!(
        message(&ws, cx),
        "b.txt is gone from disk since it was read (`:w!` to write it again)"
    );
    assert!(!project.path("b.txt").exists());
    ex("w!", cx);
    assert_eq!(project.read("b.txt"), "b\nmore\n");

    // A tab with no changes takes the file's, as before, and says nothing.
    forget_message(cx);
    elsewhere("b.txt", "new b\n", 30);
    ex("workspace.sync", cx);
    assert_eq!(text(&ws, cx), "new b\n");
    assert_eq!(message(&ws, cx), "");
}

/// Run an ex command line, as typed.
fn ex_line(line: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(":");
    cx.simulate_input(line);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
}

/// A workspace that keeps unsaved changes in `state`, with `files` open
/// after.
fn open_keeping<'a>(
    project: &Project,
    state: &Project,
    files: &[&str],
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    let (ws, cx) = open(project, &[], cx);
    let dir = state.0.clone();
    cx.update(|_, cx| cx.global_mut::<crate::Settings>().recovery_dir = Some(dir));
    for file in files {
        ex_line(&format!("e {file}"), cx);
    }
    (ws, cx)
}

/// What is kept of `file`'s unsaved changes in `state`.
fn kept(project: &Project, state: &Project, file: &str) -> Option<crate::recovery::Recovery> {
    crate::recovery::read(&state.0, &project.path(file))
}

/// Keep `text` as a med that is gone, or one of `pid`, left it.
fn leave(project: &Project, state: &Project, file: &str, base: &str, text: &str, pid: u32) {
    let mut kept = crate::recovery::Recovery::new(
        project.path(file),
        crate::recovery::id(base),
        text.to_string(),
        4,
    );
    kept.pid = pid;
    let keeper = crate::recovery::Keeper::default();
    keeper.write(keeper.now(), &state.0, &kept);
}

/// A process that is not running: none holds its lock.
const GONE: u32 = u32::MAX - 3;

fn after(milliseconds: u64, cx: &mut VisualTestContext) {
    cx.executor()
        .advance_clock(Duration::from_millis(milliseconds));
    cx.run_until_parked();
}

fn add_line(line: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes("shift-g o");
    cx.simulate_input(line);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
}

#[gpui::test]
fn unsaved_changes_are_kept_until_there_are_none(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n"), ("b.txt", "b\n")]);
    let state = Project::new(&[]);
    let (ws, cx) = open_keeping(&project, &state, &["a.txt"], cx);

    // Kept once the text stays as it is for a second.
    add_line("two", cx);
    after(500, cx);
    assert_eq!(kept(&project, &state, "a.txt"), None);
    after(1000, cx);
    let kept_now = kept(&project, &state, "a.txt").unwrap();
    assert_eq!(kept_now.text, "one\ntwo\n");
    assert_eq!(kept_now.pid, std::process::id());
    assert!(kept_now.fits("one\n"));

    // Gone once saved.
    ex_line("w", cx);
    assert_eq!(kept(&project, &state, "a.txt"), None);

    // Gone once undone back to the file.
    add_line("three", cx);
    after(2000, cx);
    assert!(kept(&project, &state, "a.txt").is_some());
    cx.simulate_keystrokes("u");
    cx.run_until_parked();
    assert!(!dirty(&ws, cx));
    assert_eq!(kept(&project, &state, "a.txt"), None);

    // Typed all along, still kept within 15 seconds.
    cx.simulate_keystrokes("shift-g o");
    for at in 1..=40 {
        cx.simulate_input("x");
        after(500, cx);
        let there = kept(&project, &state, "a.txt").is_some();
        if at == 10 {
            assert!(!there, "kept while typed, after {at} keys");
        }
        if at == 34 {
            assert!(there, "not kept while typed, after {at} keys");
        }
    }
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();

    // Gone with the tab closed with `!`.
    ex_line("e b.txt", cx);
    add_line("more", cx);
    after(2000, cx);
    assert!(kept(&project, &state, "b.txt").is_some());
    ex_line("q!", cx);
    assert_eq!(kept(&project, &state, "b.txt"), None);
    assert_eq!(tab_titles(&ws, cx).len(), 1);
    // The other file's still kept.
    assert!(kept(&project, &state, "a.txt").is_some());
}

#[gpui::test]
fn unsaved_changes_left_behind_come_back(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n")]);
    let state = Project::new(&[]);
    leave(&project, &state, "a.txt", "one\n", "one\nkept\n", GONE);
    let (ws, cx) = open_keeping(&project, &state, &["a.txt"], cx);
    assert_eq!(text(&ws, cx), "one\nkept\n");
    assert!(dirty(&ws, cx));
    let said = message(&ws, cx);
    assert!(said.starts_with("a.txt: unsaved changes from "), "{said}");
    assert!(
        said.ends_with(" are back (`u` for the file as it is on disk)"),
        "{said}"
    );
    assert_eq!(cursor(&ws, cx), (2, 1));
    // This med's now.
    after(2000, cx);
    assert_eq!(
        kept(&project, &state, "a.txt").unwrap().pid,
        std::process::id()
    );

    // `u` is the file as it is on disk, and nothing is unsaved.
    cx.simulate_keystrokes("u");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "one\n");
    assert!(!dirty(&ws, cx));
    assert_eq!(kept(&project, &state, "a.txt"), None);
    cx.simulate_keystrokes("ctrl-r");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "one\nkept\n");
    assert!(dirty(&ws, cx));

    // What is the same as the file is only taken away.
    let other = Project::new(&[("c.txt", "same\n")]);
    leave(&other, &state, "c.txt", "same\n", "same\n", GONE);
    ws.update(cx, |ws, _| ws.message = None);
    ex_line(&format!("e {}", other.path("c.txt").display()), cx);
    assert_eq!(message(&ws, cx), "");
    assert!(!dirty(&ws, cx));
    assert_eq!(kept(&other, &state, "c.txt"), None);
}

#[gpui::test]
fn unsaved_changes_to_a_file_changed_since_wait_for_recover(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n"), ("b.txt", "b\n")]);
    let state = Project::new(&[]);
    leave(&project, &state, "a.txt", "old\n", "old\nkept\n", GONE);
    leave(&project, &state, "b.txt", "old b\n", "old b\nkept\n", GONE);
    let (ws, cx) = open_keeping(&project, &state, &["a.txt"], cx);
    assert_eq!(text(&ws, cx), "one\n");
    assert!(!dirty(&ws, cx));
    let said = message(&ws, cx);
    assert!(
        said.ends_with("were kept, but the file has changed since (`:recover` to take them, `:recover!` to drop them)"),
        "{said}"
    );

    // What is typed here meanwhile is not kept over them.
    add_line("here", cx);
    after(2000, cx);
    assert_eq!(kept(&project, &state, "a.txt").unwrap().text, "old\nkept\n");

    // `:recover` puts them in, as one step.
    ex_line("recover", cx);
    assert_eq!(text(&ws, cx), "old\nkept\n");
    assert!(
        message(&ws, cx).ends_with("are back (`u` to undo)"),
        "{}",
        message(&ws, cx)
    );
    cx.simulate_keystrokes("u");
    cx.run_until_parked();
    assert_eq!(text(&ws, cx), "one\nhere\n");
    cx.simulate_keystrokes("ctrl-r");
    after(2000, cx);
    let now = kept(&project, &state, "a.txt").unwrap();
    assert_eq!(
        (now.text.as_str(), now.pid),
        ("old\nkept\n", std::process::id())
    );
    ex_line("recover", cx);
    assert_eq!(message(&ws, cx), "nothing was kept for a.txt");

    // `:recover!` drops them.
    ex_line("e b.txt", cx);
    ex_line("recover!", cx);
    assert_eq!(
        message(&ws, cx),
        "the unsaved changes kept for b.txt are dropped"
    );
    assert_eq!(kept(&project, &state, "b.txt"), None);
    assert_eq!(text(&ws, cx), "b\n");
    ex_line("recover", cx);
    assert_eq!(message(&ws, cx), "nothing was kept for b.txt");
}

#[gpui::test]
fn unsaved_changes_of_a_med_still_running_are_left_alone(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n")]);
    let state = Project::new(&[]);
    // Another med, running: it holds its lock.
    let pid = GONE - 1;
    let lock = fs::File::create(state.path(&format!("{pid}.lock"))).unwrap();
    lock.lock().unwrap();
    leave(&project, &state, "a.txt", "one\n", "one\ntheirs\n", pid);

    let (ws, cx) = open_keeping(&project, &state, &["a.txt"], cx);
    assert_eq!(text(&ws, cx), "one\n");
    assert_eq!(message(&ws, cx), "a.txt has unsaved changes in another med");
    add_line("mine", cx);
    after(2000, cx);
    assert_eq!(
        kept(&project, &state, "a.txt").unwrap().text,
        "one\ntheirs\n"
    );
    ex_line("recover!", cx);
    assert_eq!(message(&ws, cx), "a.txt has unsaved changes in another med");
    assert!(kept(&project, &state, "a.txt").is_some());

    // Once they are gone, the changes here are kept.
    fs::remove_file(crate::recovery::path_for(&state.0, &project.path("a.txt"))).unwrap();
    add_line("more", cx);
    after(2000, cx);
    assert_eq!(
        kept(&project, &state, "a.txt").unwrap().text,
        "one\nmine\nmore\n"
    );
    drop(lock);
}

#[gpui::test]
fn unsaved_changes_are_kept_only_as_the_options_say(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n"), ("b.txt", "b\n")]);
    let state = Project::new(&[]);
    let (ws, cx) = open_keeping(&project, &state, &[], cx);
    ex_line("eval (set-option 'recovery false)", cx);
    ex_line("e a.txt", cx);
    add_line("two", cx);
    after(2000, cx);
    assert_eq!(fs::read_dir(&state.0).unwrap().count(), 0);

    // Too large: said once, and none kept.
    ex_line("eval (set-option 'recovery true)", cx);
    ex_line("eval (set-option 'recovery-max-size 6)", cx);
    ex_line("e b.txt", cx);
    add_line("more", cx);
    after(2000, cx);
    assert_eq!(
        message(&ws, cx),
        "b.txt is too large for its unsaved changes to be kept (recovery-max-size)"
    );
    ws.update(cx, |ws, _| ws.message = None);
    add_line("and more", cx);
    after(2000, cx);
    assert_eq!(message(&ws, cx), "");
    assert_eq!(fs::read_dir(&state.0).unwrap().count(), 0);

    // A delay of its own.
    ex_line("eval (set-option 'recovery-max-size 1000)", cx);
    ex_line("eval (set-option 'recovery-delay 5000)", cx);
    ex_line("e a.txt", cx);
    ex_line("e! ", cx);
    add_line("later", cx);
    after(3000, cx);
    assert_eq!(kept(&project, &state, "a.txt"), None);
    after(3000, cx);
    assert!(kept(&project, &state, "a.txt").is_some());
}

#[gpui::test]
fn unsaved_changes_left_behind_are_said_and_listed(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\n"), ("src/b.txt", "b\n"), ("c.txt", "c\n")]);
    let elsewhere = Project::new(&[("d.txt", "d\n")]);
    let state = Project::new(&[]);
    leave(&project, &state, "a.txt", "one\n", "one\nkept\n", GONE);
    leave(
        &project,
        &state,
        "src/b.txt",
        "old b\n",
        "old b\nkept\n",
        GONE,
    );
    leave(&elsewhere, &state, "d.txt", "d\n", "d\nkept\n", GONE);
    let dir = state.0.clone();
    cx.update(|cx| {
        crate::init(cx);
        let settings = cx.global_mut::<crate::Settings>();
        settings.lsp = false;
        settings.recovery_dir = Some(dir);
        bind_example_keys(cx);
    });
    let root = project.0.clone();
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new(root, Vec::new(), window, cx));
    cx.run_until_parked();

    // Those of the project are said on opening; not the other's.
    assert_eq!(
        message(&ws, cx),
        "2 files have unsaved changes kept from before: :workspace.recover_list"
    );
    // Run for the window, as a program the window starts is.
    let eval = |source: &str, cx: &mut VisualTestContext| {
        ex_line(&format!("eval {source}"), cx);
        message(&ws, cx)
    };
    let listed = "(map (fn (file) (list (get file :path) (get file :stale))) (recovery-files))";
    assert_eq!(eval(listed, cx), r#"(("a.txt" false) ("src/b.txt" true))"#);

    // With nothing to list them, the first is opened, and taken up.
    ex_line("workspace.recover_list", cx);
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));
    assert_eq!(text(&ws, cx), "one\nkept\n");
    assert_eq!(cursor(&ws, cx), (2, 1));
    assert_eq!(
        message(&ws, cx),
        "The first of 2 files with unsaved changes kept"
    );
    assert_eq!(eval(listed, cx), r#"(("src/b.txt" true))"#);

    // A program lists them.
    lisp("(def listed nil)", cx);
    lisp(
        "(add-hook 'locations (fn (places) (set! listed places)))",
        cx,
    );
    ex_line("workspace.recover_list", cx);
    assert_eq!(
        lisp("(map (fn (place) (get place :file)) listed)", cx),
        r#"("src/b.txt")"#
    );
    let label = lisp("(get (car listed) :text)", cx);
    assert!(label.starts_with("\"unsaved changes from "), "{label}");
    assert!(label.ends_with(", the file changed since\""), "{label}");

    // None left, none to list.
    ex_line("e src/b.txt", cx);
    ex_line("recover!", cx);
    assert_eq!(eval("(recovery-files)", cx), "nil");
    ex_line("workspace.recover_list", cx);
    assert_eq!(
        message(&ws, cx),
        "No unsaved changes are kept for the project's files"
    );

    // Said both: those put back in a file opened, and the others.
    leave(&project, &state, "c.txt", "c\n", "c\nkept\n", GONE);
    leave(&project, &state, "src/b.txt", "b\n", "b\nkept\n", GONE);
    let root = project.0.clone();
    let files = vec![project.path("c.txt")];
    let (other, cx) = cx.add_window_view(|window, cx| Workspace::new(root, files, window, cx));
    cx.run_until_parked();
    assert_eq!(text(&other, cx), "c\nkept\n");
    let said = message(&other, cx);
    assert!(said.starts_with("c.txt: unsaved changes from "), "{said}");
    assert!(
        said.ends_with(
            " are back (`u` for the file as it is on disk); src/b.txt has unsaved changes kept from before: :workspace.recover_list"
        ),
        "{said}"
    );
}

#[gpui::test]
fn the_session_is_kept_a_moment_after_the_tabs_change(cx: &mut TestAppContext) {
    use crate::session::Saved;
    let project = Project::new(&[("a.txt", "a\n"), ("b.txt", "b1\nb2\n"), ("c.txt", "c\n")]);
    let state = project.path(".state");
    let dir = state.clone();
    cx.update(|cx| {
        crate::init(cx);
        let settings = cx.global_mut::<crate::Settings>();
        settings.lsp = false;
        settings.session_dir = Some(dir);
        bind_example_keys(cx);
    });
    // The files of the session kept, with the line of each.
    let kept = || -> Vec<(String, usize)> {
        let session = crate::session::read(&state, &project.0).unwrap();
        let Some(Saved::Pane(pane)) = session.map(|session| session.layout) else {
            return Vec::new();
        };
        let tabs = pane.tabs.into_iter().map(|tab| {
            let name = tab.path.file_name().unwrap().to_string_lossy().into_owned();
            (name, tab.line)
        });
        tabs.collect()
    };
    let root = project.0.clone();
    let (_ws, vcx) = cx.add_window_view(|window, cx| Workspace::new(root, Vec::new(), window, cx));
    vcx.run_until_parked();

    ex_line("e a.txt", vcx);
    after(1000, vcx);
    assert_eq!(kept(), []);
    ex_line("e b.txt", vcx);
    after(1500, vcx);
    // Two seconds after the last change.
    assert_eq!(kept(), []);
    after(600, vcx);
    assert_eq!(kept(), [("a.txt".into(), 0), ("b.txt".into(), 0)]);

    // The cursor moving does not keep it; it is kept as it is then.
    vcx.simulate_keystrokes("j");
    after(3000, vcx);
    assert_eq!(kept(), [("a.txt".into(), 0), ("b.txt".into(), 0)]);
    ex_line("q", vcx);
    after(2100, vcx);
    assert_eq!(kept(), [("a.txt".into(), 0)]);
    ex_line("e b.txt", vcx);
    vcx.simulate_keystrokes("j");
    ex_line("e c.txt", vcx);
    after(2100, vcx);
    let all = [
        ("a.txt".into(), 0),
        ("b.txt".into(), 1),
        ("c.txt".into(), 0),
    ];
    assert_eq!(kept(), all);

    // A window opened on files keeps no session.
    let root = project.0.clone();
    let files = vec![project.path("c.txt")];
    let (_other, vcx) = cx.add_window_view(|window, cx| Workspace::new(root, files, window, cx));
    vcx.run_until_parked();
    ex_line("e b.txt", vcx);
    after(3000, vcx);
    assert_eq!(kept(), all);

    // Restored with its unsaved changes back, a file has the cursor they
    // were kept with, not the session's.
    let state_dir = Project::new(&[]);
    leave(&project, &state_dir, "a.txt", "a\n", "a\nb\nc\n", GONE);
    let dir = state_dir.0.clone();
    vcx.update(|_, cx| cx.global_mut::<crate::Settings>().recovery_dir = Some(dir));
    let root = project.0.clone();
    let (restored, vcx) =
        cx.add_window_view(|window, cx| Workspace::new(root, Vec::new(), window, cx));
    vcx.run_until_parked();
    ex_line("e a.txt", vcx);
    assert_eq!(active_file(&restored, vcx), Some(project.path("a.txt")));
    assert_eq!(text(&restored, vcx), "a\nb\nc\n");
    assert_eq!(cursor(&restored, vcx), (3, 1));
}

#[gpui::test]
fn the_first_window_says_the_last_panic(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n")]);
    let log = project.path("crash/2026-12-08T01-20-33.log");
    let unsaid = log.clone();
    cx.update(|cx| {
        crate::init(cx);
        cx.global_mut::<crate::Settings>().lsp = false;
        cx.set_global(crate::crash::Unsaid(Some(unsaid)));
        bind_example_keys(cx);
        // The init file has something to say too.
        crate::script::eval("(message \"from the init file\")", cx).unwrap();
    });
    let root = project.0.clone();
    let files = vec![project.path("a.txt")];
    let (ws, vcx) = cx.add_window_view(|window, cx| Workspace::new(root, files, window, cx));
    vcx.run_until_parked();
    assert_eq!(
        message(&ws, vcx),
        format!(
            "med ran into a bug last time; what it said is in {}; from the init file",
            log.display()
        )
    );
    let root = project.0.clone();
    let (other, vcx) =
        cx.add_window_view(|window, cx| Workspace::new(root, Vec::new(), window, cx));
    vcx.run_until_parked();
    assert!(!message(&other, vcx).contains("bug"));
}

#[gpui::test]
fn the_files_with_changes_are_saved_on_leaving_the_window(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        ("b.txt", "b\n"),
        ("c.txt", "c\n"),
        ("d.txt", "d\n"),
    ]);
    let (ws, cx) = open_with(&[AUTO_SAVE], &project, &["a.txt"], cx);
    // A window under test is not the one keys go to until it is made so.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    lisp("(def focused 0)", cx);
    lisp(
        "(add-hook 'window-focused (fn () (set! focused (+ focused 1))))",
        cx,
    );
    add_line("a2", cx);
    ex_line("e b.txt", cx);
    add_line("b2", cx);
    // Changed on disk since: left for `:w` to say so.
    ex_line("e c.txt", cx);
    add_line("c2", cx);
    let path = project.path("c.txt");
    fs::write(&path, "c on disk\n").unwrap();
    let later = std::time::SystemTime::now() + Duration::from_secs(30);
    let file = fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(later).unwrap();
    // A tab of no file, and one in the middle of an insert.
    ex_line("enew", cx);
    cx.simulate_input("no file");
    cx.simulate_keystrokes("escape");
    ex_line("e d.txt", cx);
    cx.simulate_keystrokes("shift-g o");
    cx.simulate_input("d2");
    cx.run_until_parked();
    ws.update(cx, |ws, _| ws.message = None);

    cx.deactivate_window();
    assert_eq!(project.read("a.txt"), "a\na2\n");
    assert_eq!(project.read("b.txt"), "b\nb2\n");
    assert_eq!(project.read("c.txt"), "c on disk\n");
    assert_eq!(project.read("d.txt"), "d\n");
    assert_eq!(message(&ws, cx), "");
    // c.txt, the tab of no file and d.txt.
    let unsaved = ws.read_with(cx, |ws, cx| {
        let editors = ws.all_editors();
        editors
            .filter(|editor| editor.read(cx).buf.has_changes())
            .count()
    });
    assert_eq!(unsaved, 3);

    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert_eq!(lisp("focused", cx), "1");

    // Turned off, nothing is saved.
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    ex_line("auto-save.toggle", cx);
    assert_eq!(
        message(&ws, cx),
        "Files are no longer saved on leaving the window"
    );
    cx.deactivate_window();
    assert_eq!(project.read("d.txt"), "d\n");
    ex_line("auto-save.toggle", cx);
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    cx.deactivate_window();
    assert_eq!(project.read("d.txt"), "d\nd2\n");

    // Quitting with `!` lets the changes go: they are not saved on the
    // way out.
    add_line("let go", cx);
    let saved = cx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.let_unsaved_go(cx);
            ws.save_files(window, cx)
        })
    });
    assert!(saved.is_empty(), "{saved:?}");
    assert_eq!(project.read("d.txt"), "d\nd2\n");
}

/// Have the editor up say there are places to choose among, as it does
/// of what a language server answers: each a file, with a line and a
/// column from 0.
fn say_places(
    ws: &Entity<Workspace>,
    what: &'static str,
    keep: bool,
    places: &[(PathBuf, u32, u32)],
    cx: &mut VisualTestContext,
) {
    let places = places
        .iter()
        .map(|(path, line, column)| {
            let at = lsp_types::Position::new(*line, *column);
            let uri = crate::lsp::path_to_uri(path).unwrap();
            crate::lsp::Place {
                location: lsp_types::Location::new(uri, lsp_types::Range::new(at, at)),
                label: None,
            }
        })
        .collect();
    let said = crate::editor::EditorEvent::Locations { what, keep, places };
    ws.update(cx, |ws, cx| {
        let editor = ws.active_editor().unwrap().clone();
        editor.update(cx, |_, cx| cx.emit(said));
    });
    cx.run_until_parked();
}

#[gpui::test]
fn a_list_of_places_is_gone_through_one_by_one(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.rs", "one\ntwo\nthree\n"), ("b.rs", "four\n  five\n")]);
    let (ws, cx) = open(&project, &["a.rs"], cx);
    let (a, b) = (project.path("a.rs"), project.path("b.rs"));
    let at = |cx: &mut VisualTestContext| (active_file(&ws, cx).unwrap(), cursor(&ws, cx));

    // Before there was ever a list.
    cx.simulate_keystrokes("] q");
    assert_eq!(message(&ws, cx), "There is no list of places");
    ex_line("colder", cx);
    assert_eq!(message(&ws, cx), "There is no list of places");

    // With no program to list them, the first is gone to, and the others
    // are there to go on to.
    let references = [(a.clone(), 0, 0), (a.clone(), 2, 2), (b.clone(), 1, 2)];
    say_places(&ws, "references", true, &references, cx);
    assert_eq!(at(cx), (a.clone(), (1, 1)));
    assert_eq!(message(&ws, cx), "1 of 3 references: one");
    cx.simulate_keystrokes("] q");
    assert_eq!(at(cx), (a.clone(), (3, 3)));
    assert_eq!(message(&ws, cx), "2 of 3 references: three");
    cx.simulate_keystrokes("] q");
    assert_eq!(at(cx), (b.clone(), (2, 3)));
    assert_eq!(message(&ws, cx), "3 of 3 references: five");

    // The list does not go round.
    cx.simulate_keystrokes("] q");
    assert_eq!(at(cx), (b.clone(), (2, 3)));
    assert_eq!(message(&ws, cx), "The last of 3 references");

    // Each place gone to is a jump, and going back leaves the list where
    // it was.
    cx.simulate_keystrokes("ctrl-o");
    assert_eq!(at(cx), (a.clone(), (3, 3)));
    cx.simulate_keystrokes("j [ q");
    assert_eq!(at(cx), (a.clone(), (3, 3)));
    assert_eq!(message(&ws, cx), "2 of 3 references: three");

    // A count is that many places, as far as there are.
    cx.simulate_keystrokes("2 [ q");
    assert_eq!(at(cx), (a.clone(), (1, 1)));
    cx.simulate_keystrokes("[ q");
    assert_eq!(message(&ws, cx), "The first of 3 references");
    cx.simulate_keystrokes("5 ] q");
    assert_eq!(at(cx), (b.clone(), (2, 3)));
    cx.simulate_keystrokes("[ shift-q");
    assert_eq!(at(cx), (a.clone(), (1, 1)));
    cx.simulate_keystrokes("] shift-q");
    assert_eq!(at(cx), (b.clone(), (2, 3)));

    // By vim's names, and by number.
    ex_line("cfirst", cx);
    assert_eq!(at(cx), (a.clone(), (1, 1)));
    ex_line("cn", cx);
    assert_eq!(at(cx), (a.clone(), (3, 3)));
    ex_line("cn", cx);
    ex_line("cp", cx);
    assert_eq!(message(&ws, cx), "2 of 3 references: three");
    ex_line("clast", cx);
    assert_eq!(at(cx), (b.clone(), (2, 3)));
    ex_line("cc 2", cx);
    assert_eq!(at(cx), (a.clone(), (3, 3)));
    cx.simulate_keystrokes("g g");
    ex_line("cc", cx);
    assert_eq!(at(cx), (a.clone(), (3, 3)));
    assert_eq!(message(&ws, cx), "2 of 3 references: three");
    ex_line("cc 9", cx);
    assert_eq!(message(&ws, cx), "There are 3 references");
    ex_line("cc x", cx);
    assert_eq!(message(&ws, cx), "Not the number of a place: x");
    assert_eq!(at(cx), (a.clone(), (3, 3)));

    // The symbols of a file are to choose one of, and are no list.
    say_places(
        &ws,
        "symbols",
        false,
        &[(a.clone(), 1, 0), (a.clone(), 2, 0)],
        cx,
    );
    assert_eq!(at(cx), (a.clone(), (2, 1)));
    assert_eq!(message(&ws, cx), "The first of 2 symbols");
    ex_line("colder", cx);
    assert_eq!(message(&ws, cx), "There is no older list of places");
    cx.simulate_keystrokes("] q");
    assert_eq!(message(&ws, cx), "3 of 3 references: five");

    // Another list, and back to the one before it, which is where it was
    // left. The cursor stays until a place is asked for.
    say_places(&ws, "callers", true, &[(a.clone(), 1, 0)], cx);
    assert_eq!(at(cx), (a.clone(), (2, 1)));
    assert_eq!(message(&ws, cx), "1 of 1 callers: two");
    cx.simulate_keystrokes("] q");
    assert_eq!(message(&ws, cx), "The last of 1 callers");
    ex_line("colder", cx);
    assert_eq!(message(&ws, cx), "references, 3 of 3 (list 1 of 2)");
    assert_eq!(at(cx), (a.clone(), (2, 1)));
    ex_line("cc", cx);
    assert_eq!(at(cx), (b.clone(), (2, 3)));
    ex_line("cnewer", cx);
    assert_eq!(message(&ws, cx), "callers, 1 of 1 (list 2 of 2)");
    ex_line("cnewer", cx);
    assert_eq!(message(&ws, cx), "There is no newer list of places");

    // A list made after going back takes the place of the newer ones.
    ex_line("colder", cx);
    say_places(
        &ws,
        "types",
        true,
        &[(b.clone(), 0, 0), (a.clone(), 0, 0)],
        cx,
    );
    assert_eq!(message(&ws, cx), "1 of 2 types: four");
    ex_line("colder", cx);
    assert_eq!(message(&ws, cx), "references, 3 of 3 (list 1 of 2)");
}

#[gpui::test]
fn a_program_lists_places_that_stay_to_go_through(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.rs", "one\ntwo\nthree\n")]);
    let (ws, cx) = open(&project, &["a.rs"], cx);
    let a = project.path("a.rs");
    lisp("(def listed nil)", cx);
    lisp(
        "(add-hook 'locations (fn (places) (set! listed (length places))))",
        cx,
    );

    // The program has them to show, and the cursor stays; the list is
    // there all the same, with no place of it gone to yet.
    say_places(
        &ws,
        "references",
        true,
        &[(a.clone(), 1, 0), (a.clone(), 2, 0)],
        cx,
    );
    assert_eq!(lisp("listed", cx), "2");
    assert_eq!(cursor(&ws, cx), (1, 1));
    cx.simulate_keystrokes("] q");
    assert_eq!(cursor(&ws, cx), (2, 1));
    assert_eq!(message(&ws, cx), "1 of 2 references: two");
    cx.simulate_keystrokes("] q");
    assert_eq!(cursor(&ws, cx), (3, 1));
}

#[gpui::test]
fn a_place_whose_file_is_gone_is_passed_over(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.rs", "one\ntwo\n"),
        ("gone.rs", "was\n"),
        ("c.rs", "see\n"),
    ]);
    let (ws, cx) = open(&project, &["a.rs"], cx);
    let (a, gone, c) = (
        project.path("a.rs"),
        project.path("gone.rs"),
        project.path("c.rs"),
    );
    let places = [(a.clone(), 1, 0), (gone.clone(), 0, 0), (c.clone(), 0, 0)];
    say_places(&ws, "references", true, &places, cx);
    assert_eq!(cursor(&ws, cx), (2, 1));
    fs::remove_file(&gone).unwrap();

    // It is said, and no tab is opened on a file that is not there.
    cx.simulate_keystrokes("] q");
    assert_eq!(
        message(&ws, cx),
        "2 of 3 references: gone.rs is no longer there"
    );
    assert_eq!(active_file(&ws, cx), Some(a.clone()));
    cx.simulate_keystrokes("] q");
    assert_eq!(active_file(&ws, cx), Some(c));
    assert_eq!(message(&ws, cx), "3 of 3 references: see");
    cx.simulate_keystrokes("[ q");
    assert_eq!(
        message(&ws, cx),
        "2 of 3 references: gone.rs is no longer there"
    );
    cx.simulate_keystrokes("[ q");
    assert_eq!(active_file(&ws, cx), Some(a));
}

#[gpui::test]
fn each_window_has_its_own_lists_of_places(cx: &mut TestAppContext) {
    let a = Project::new(&[("a.txt", "one\ntwo\n")]);
    let b = Project::new(&[("b.txt", "three\n")]);
    let list = a.path(".state/projects");
    let mut windows = open_projects(&[&a, &b], list, cx);
    let (ws_b, mut cx_b) = windows.pop().unwrap();
    let (ws_a, mut cx_a) = windows.pop().unwrap();
    ex_line("e a.txt", &mut cx_a);
    ex_line("e b.txt", &mut cx_b);

    let file = a.path("a.txt");
    let places = [(file.clone(), 0, 0), (file, 1, 0)];
    say_places(&ws_a, "references", true, &places, &mut cx_a);
    assert_eq!(message(&ws_a, &mut cx_a), "1 of 2 references: one");

    cx_b.simulate_keystrokes("] q");
    assert_eq!(message(&ws_b, &mut cx_b), "There is no list of places");
    assert_eq!(active_file(&ws_b, &mut cx_b), Some(b.path("b.txt")));
    cx_a.simulate_keystrokes("] q");
    assert_eq!(message(&ws_a, &mut cx_a), "2 of 2 references: two");
}

#[gpui::test]
fn the_places_of_a_list_go_where_their_text_goes(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.rs", "one\ntwo\nthree\nfour\n")]);
    let (ws, cx) = open(&project, &["a.rs"], cx);
    let a = project.path("a.rs");
    let places = [(a.clone(), 1, 0), (a.clone(), 2, 2), (a.clone(), 3, 0)];
    say_places(&ws, "references", true, &places, cx);
    assert_eq!(cursor(&ws, cx), (2, 1));

    // Lines put in above: the places are of the text that was there.
    cx.simulate_keystrokes("g g shift-o x escape shift-o y escape");
    assert_eq!(text(&ws, cx), "y\nx\none\ntwo\nthree\nfour\n");
    cx.simulate_keystrokes("] q");
    assert_eq!(cursor(&ws, cx), (5, 3));
    cx.simulate_keystrokes("] q");
    assert_eq!(cursor(&ws, cx), (6, 1));
    // Said as it was when the list was made.
    assert_eq!(message(&ws, cx), "3 of 3 references: four");
    cx.simulate_keystrokes("2 [ q");
    assert_eq!(cursor(&ws, cx), (4, 1));

    // A line opened at the place itself is before it.
    cx.simulate_keystrokes("shift-o z escape ] q [ q");
    assert_eq!(cursor(&ws, cx), (5, 1));

    // Taken back, they are where they were.
    cx.simulate_keystrokes("u u u");
    assert_eq!(text(&ws, cx), "one\ntwo\nthree\nfour\n");
    cx.simulate_keystrokes("] q");
    assert_eq!(cursor(&ws, cx), (3, 3));
    cx.simulate_keystrokes("] q");
    assert_eq!(cursor(&ws, cx), (4, 1));

    // The line of a place taken out: the place stays, where the line
    // was.
    cx.simulate_keystrokes("g g j d d");
    assert_eq!(text(&ws, cx), "one\nthree\nfour\n");
    ex_line("cfirst", cx);
    assert_eq!(cursor(&ws, cx), (2, 1));
    assert_eq!(message(&ws, cx), "1 of 3 references: two");
    cx.simulate_keystrokes("] q");
    assert_eq!(cursor(&ws, cx), (2, 3));
    cx.simulate_keystrokes("] q");
    assert_eq!(cursor(&ws, cx), (3, 1));

    // The places of an older list go with the text as well.
    say_places(&ws, "callers", true, &[(a.clone(), 0, 0)], cx);
    cx.simulate_keystrokes("shift-o t o p escape");
    ex_line("colder", cx);
    ex_line("cc", cx);
    assert_eq!(cursor(&ws, cx), (4, 1));
    ex_line("cnewer", cx);
    ex_line("cc", cx);
    assert_eq!(cursor(&ws, cx), (2, 1));
}

#[gpui::test]
fn a_file_closed_keeps_its_places_where_they_went(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.rs", "a\n"),
        ("b.rs", "one\ntwo\nthree\n"),
        // A language server counts the first char of this as two.
        ("c.rs", "😀 foo(bar)\n"),
    ]);
    let (ws, cx) = open(&project, &["a.rs"], cx);
    let (a, b, c) = (
        project.path("a.rs"),
        project.path("b.rs"),
        project.path("c.rs"),
    );
    let places = [(b.clone(), 1, 0), (b.clone(), 2, 1), (c.clone(), 0, 7)];
    say_places(&ws, "references", true, &places, cx);
    assert_eq!(active_file(&ws, cx), Some(b.clone()));
    assert_eq!(cursor(&ws, cx), (2, 1));

    // Changed, written and closed.
    cx.simulate_keystrokes("g g shift-o n e w escape");
    ex_line("w", cx);
    ex_line("q", cx);
    assert_eq!(active_file(&ws, cx), Some(a.clone()));
    assert_eq!(project.read("b.rs"), "new\none\ntwo\nthree\n");

    // Opened again for its places, which are where the text went.
    cx.simulate_keystrokes("] q");
    assert_eq!(active_file(&ws, cx), Some(b.clone()));
    assert_eq!(cursor(&ws, cx), (4, 2));
    cx.simulate_keystrokes("[ q");
    assert_eq!(cursor(&ws, cx), (3, 1));

    // The column a server gave is in its own units: on the right char.
    ex_line("clast", cx);
    assert_eq!(active_file(&ws, cx), Some(c.clone()));
    assert_eq!(cursor(&ws, cx), (1, 7));
    // Once the file was open the place is kept in chars, as the text
    // has it.
    cx.simulate_keystrokes("shift-i x escape");
    ex_line("w", cx);
    ex_line("q", cx);
    assert_eq!(project.read("c.rs"), "x😀 foo(bar)\n");
    let kept = ws.read_with(cx, |ws, _| {
        let place = &ws.places.current().unwrap().items[2];
        (place.line, place.col, place.utf16)
    });
    assert_eq!(kept, (0, 7, false));
    ex_line("cc", cx);
    assert_eq!(active_file(&ws, cx), Some(c));
    assert_eq!(cursor(&ws, cx), (1, 8));
}

#[gpui::test]
fn the_places_of_a_file_read_again_stay_with_it(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.rs", "one\ntwo\nthree\nfour\nfive\n")]);
    let (ws, cx) = open(&project, &["a.rs"], cx);
    let a = project.path("a.rs");
    let places = [(a.clone(), 1, 0), (a.clone(), 3, 2), (a.clone(), 4, 0)];
    say_places(&ws, "references", true, &places, cx);

    // Lines put in above by another program: the places go with their
    // text.
    fs::write(&a, "zero\nnil\none\ntwo\nthree\nfour\nfive\n").unwrap();
    ex_line("e!", cx);
    assert_eq!(text(&ws, cx), "zero\nnil\none\ntwo\nthree\nfour\nfive\n");
    ex_line("cfirst", cx);
    assert_eq!(cursor(&ws, cx), (4, 1));
    cx.simulate_keystrokes("] q");
    assert_eq!(cursor(&ws, cx), (6, 3));
    cx.simulate_keystrokes("] q");
    assert_eq!(cursor(&ws, cx), (7, 1));

    // Changed at both its ends, all between is new for all that is
    // known: the places there stay on their lines.
    fs::write(&a, "ZERO\nnil\none\ntwo\nthree\nfour\nFIVE\n").unwrap();
    ex_line("e!", cx);
    ex_line("cfirst", cx);
    assert_eq!(cursor(&ws, cx), (4, 1));
    cx.simulate_keystrokes("] q");
    assert_eq!(cursor(&ws, cx), (6, 3));
    cx.simulate_keystrokes("] q");
    assert_eq!(cursor(&ws, cx), (7, 1));

    // Shorter than a place is far down: its last line.
    fs::write(&a, "A\nb\n").unwrap();
    ex_line("e!", cx);
    ex_line("clast", cx);
    assert_eq!(cursor(&ws, cx), (2, 1));
}

#[gpui::test]
fn a_program_adds_what_the_picker_picks_from(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n")]);
    let (ws, cx) = open_with(&[PICKER], &project, &["a.txt"], cx);
    lisp(
        r#"(def chosen nil)
           (def fruit (list (list :label "Apple" :detail "red" :n 1)
                            (list :label "pear" :detail "green" :n 2)
                            (list :label "grape" :detail "Red wine" :n 3)))
           (picker-source 'fruit
             :description "Pick a fruit"
             :placeholder "Fruit…"
             :load (fn (give) (give fruit))
             :confirm (fn (item) (set! chosen item)))"#,
        cx,
    );
    let labels =
        |cx: &mut VisualTestContext| lisp("(map (fn (item) (get item :label)) (picker-items))", cx);

    // The source has a command of its name, said as it was described.
    let description = cx.update(|_, cx| {
        let commands = cx.global::<crate::commands::Commands>();
        commands.get("picker.fruit").unwrap().description.clone()
    });
    assert_eq!(description, "Pick a fruit");
    ex_line("picker.fruit", cx);
    assert!(shown("picker", cx));
    assert_eq!(lisp("(picker-source-name)", cx), "fruit");
    assert_eq!(labels(cx), r#"("Apple" "pear" "grape")"#);

    // What is typed narrows the rows to those with its letters, in that
    // order, in the label or the detail: next to each other or not.
    cx.simulate_input("gp");
    cx.run_until_parked();
    assert_eq!(labels(cx), r#"("grape")"#);
    // One with what is typed in its label comes before one with it only
    // in the detail.
    cx.simulate_keystrokes("backspace");
    cx.run_until_parked();
    assert_eq!(labels(cx), r#"("grape" "pear")"#);
    cx.simulate_keystrokes("backspace");
    cx.run_until_parked();
    assert_eq!(labels(cx), r#"("Apple" "pear" "grape")"#);
    cx.simulate_input("red");
    cx.run_until_parked();
    assert_eq!(labels(cx), r#"("Apple" "grape")"#);
    assert_eq!(lisp("(picker-query)", cx), "\"red\"");
    cx.simulate_keystrokes("ctrl-n");
    cx.run_until_parked();
    assert_eq!(lisp("(get (picker-item) :n)", cx), "3");

    // The row chosen goes to the source as it was given, and the picker
    // is put away.
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(!shown("picker", cx));
    assert_eq!(
        lisp("chosen", cx),
        r#"(:label "grape" :detail "Red wine" :n 3)"#
    );
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));

    // With nothing of its own to do, a row with a path is a file to open.
    fs::write(project.path("b.txt"), "one\ntwo\n").unwrap();
    let path = format!("{:?}", project.path("b.txt").display().to_string());
    lisp(
        &format!(
            "(picker-source 'fruit
               :load (fn (give) (give (list (list :label \"b\" :path {path} :line 2 :col 2)))))"
        ),
        cx,
    );
    // The source of that name is another now, described for want of
    // better by its name.
    let description = cx.update(|_, cx| {
        let commands = cx.global::<crate::commands::Commands>();
        commands.get("picker.fruit").unwrap().description.clone()
    });
    assert_eq!(description, "Pick from fruit");
    ex_line("picker.fruit", cx);
    assert_eq!(labels(cx), r#"("b")"#);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(active_file(&ws, cx), Some(project.path("b.txt")));
    assert_eq!(cursor(&ws, cx), (2, 2));

    // A source gives its rows one way, not both and not neither.
    for source in [
        "(picker-source 'none :description \"None\")",
        "(picker-source 'both :load (fn (give) nil) :search (fn (query give) nil))",
    ] {
        let said = cx.update(|_, cx| crate::script::eval(source, cx));
        let said = said.unwrap_err().to_string();
        assert!(said.contains("needs a :load or a :search"), "{said}");
    }
    let said = cx.update(|_, cx| crate::script::eval("(picker-open 'none)", cx));
    let said = said.unwrap_err().to_string();
    assert!(said.contains("there is no source called none"), "{said}");
}

#[gpui::test]
fn the_picker_drops_rows_that_come_too_late(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n")]);
    let (_ws, cx) = open_with(&[PICKER], &project, &["a.txt"], cx);
    // Sources that give their rows when a key says so: ctrl-g what was
    // asked for last, ctrl-t what was asked for first.
    lisp(
        r#"(def asked nil)
           (def gives nil)
           (defn found (query) (list (list :label (str "found " query))))
           (picker-source 'slow
             :min-query 2
             :search (fn (query give)
                       (set! asked (cons query asked))
                       (set! gives (cons give gives))))
           (picker-source 'late
             :load (fn (give)
                     (set! asked (cons "all" asked))
                     (set! gives (cons give gives))))
           (defcommand "user.give-last" "Give the rows asked for last"
             (fn () ((first gives) (found (first asked)))))
           (defcommand "user.give-first" "Give the rows asked for first"
             (fn () ((last gives) (found (last asked)))))
           (bind 'picker "<C-g>" "user.give-last")
           (bind 'picker "<C-t>" "user.give-first")"#,
        cx,
    );
    let labels =
        |cx: &mut VisualTestContext| lisp("(map (fn (item) (get item :label)) (picker-items))", cx);

    // A search is asked for each time what is typed changes, once
    // enough is typed.
    ex_line("picker.slow", cx);
    assert_eq!(lisp("asked", cx), "nil");
    cx.simulate_input("a");
    cx.run_until_parked();
    assert_eq!(lisp("(list asked picker-busy)", cx), "(nil false)");
    cx.simulate_input("b");
    cx.run_until_parked();
    assert_eq!(lisp("(list asked picker-busy)", cx), r#"(("ab") true)"#);
    cx.simulate_input("c");
    cx.run_until_parked();
    assert_eq!(lisp("asked", cx), r#"("abc" "ab")"#);

    // The rows for what is no longer typed are dropped; those for what
    // is typed are shown.
    cx.simulate_keystrokes("ctrl-t");
    cx.run_until_parked();
    assert_eq!(lisp("(list (picker-items) picker-busy)", cx), "(nil true)");
    cx.simulate_keystrokes("ctrl-g");
    cx.run_until_parked();
    assert_eq!(labels(cx), r#"("found abc")"#);
    assert_eq!(lisp("picker-busy", cx), "false");
    // Less than enough typed again: no rows, and none asked for.
    cx.simulate_keystrokes("backspace");
    cx.run_until_parked();
    assert_eq!(lisp("(first asked)", cx), "\"ab\"");
    cx.simulate_keystrokes("backspace");
    cx.run_until_parked();
    assert_eq!(
        lisp("(list (picker-query) (picker-items))", cx),
        r#"("a" nil)"#
    );
    assert_eq!(lisp("(list (length asked) picker-busy)", cx), "(3 false)");

    // Rows given once the picker is put away: nothing is shown, nothing
    // comes up, and nothing is wrong.
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!shown("picker", cx));
    ex_line("user.give-last", cx);
    assert!(!shown("picker", cx));
    assert_eq!(lisp("(picker-items)", cx), "nil");

    // Rows that are all there is are waited for, and narrowed to what
    // was typed meanwhile.
    lisp("(set! asked nil) (set! gives nil)", cx);
    ex_line("picker.late", cx);
    assert_eq!(lisp("(list asked picker-busy)", cx), r#"(("all") true)"#);
    cx.simulate_input("nothing");
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-g");
    cx.run_until_parked();
    assert_eq!(labels(cx), "nil");
    cx.simulate_keystrokes("backspace backspace backspace backspace backspace backspace");
    cx.run_until_parked();
    assert_eq!(lisp("(picker-query)", cx), "\"n\"");
    assert_eq!(labels(cx), r#"("found all")"#);
    // Asked for once, however much is typed.
    assert_eq!(lisp("(length asked)", cx), "1");

    // Opened again, it asks again, and what the first time gives is no
    // longer wanted; nor is it once another source is picked from.
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    ex_line("picker.late", cx);
    assert_eq!(lisp("(length asked)", cx), "2");
    cx.simulate_keystrokes("ctrl-t");
    cx.run_until_parked();
    assert_eq!(lisp("(list (picker-items) picker-busy)", cx), "(nil true)");
    cx.simulate_keystrokes("cmd-p");
    cx.run_until_parked();
    assert_eq!(lisp("(picker-source-name)", cx), "files");
    assert_eq!(labels(cx), r#"("a.txt")"#);
    cx.simulate_keystrokes("ctrl-g");
    cx.run_until_parked();
    assert_eq!(labels(cx), r#"("a.txt")"#);
}

#[gpui::test]
fn a_few_letters_find_rows_by_what_is_in_them(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n")]);
    let (_ws, cx) = open(&project, &["a.txt"], cx);
    lisp(
        r#"(def rows (list (list :label "workspace.split" :detail "Split the pane" :n 1)
                           (list :label "workspace.save" :detail "Write the file" :n 2)
                           (list :label "window.close" :n 3)))
           (defn found (query limit fields)
             (map (fn (row) (get row :n)) (fuzzy query rows limit fields)))"#,
        cx,
    );
    // A row is found by what is after one name in it, and given whole.
    assert_eq!(
        lisp(r#"(fuzzy "wsave" rows 10 :label)"#, cx),
        r#"((:label "workspace.save" :detail "Write the file" :n 2))"#
    );
    // By what is after either of two names: both words are to be found.
    assert_eq!(lisp(r#"(found "file" 10 :label)"#, cx), "nil");
    assert_eq!(lisp(r#"(found "file" 10 '(:label :detail))"#, cx), "(2)");
    assert_eq!(
        lisp(r#"(found "save file" 10 '(:label :detail))"#, cx),
        "(2)"
    );
    assert_eq!(
        lisp(r#"(found "split file" 10 '(:label :detail))"#, cx),
        "nil"
    );
    // A row without that name is only not found.
    assert_eq!(lisp(r#"(found "pane" 10 :detail)"#, cx), "(1)");
    // Those that fit as well stay in their order, and nothing typed is
    // the first few as they are.
    assert_eq!(lisp(r#"(found "workspace" 10 :label)"#, cx), "(1 2)");
    assert_eq!(lisp(r#"(found "" 2 :label)"#, cx), "(1 2)");
    assert_eq!(lisp(r#"(found "w" 1 :label)"#, cx).len(), 3);
    // Texts are found as before, as paths.
    assert_eq!(
        lisp(
            r#"(fuzzy "snl" '("src/main.rs" "src/nested/lib.rs") 10)"#,
            cx
        ),
        r#"("src/nested/lib.rs")"#
    );
    for (wrong, said) in [
        (
            r#"(fuzzy "a" '("text") 10 :label)"#,
            "rows that go name, value",
        ),
        (r#"(fuzzy "a" rows 10 nil)"#, "the names of what to look in"),
        (r#"(fuzzy "a" rows 10)"#, "a string"),
    ] {
        let error = cx.update(|_, cx| crate::script::eval(wrong, cx));
        let error = error.unwrap_err().to_string();
        assert!(error.contains(said), "{wrong}: {error}");
    }
}

#[gpui::test]
fn programs_list_every_command(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n")]);
    let (_ws, cx) = open(&project, &["a.txt"], cx);
    lisp(
        r#"(defcommand "user.hello" "Say hello" (fn () (message "hello")))
           (bind 'normal "<Space>z" "user.hello")
           (bind 'app "cmd-shift-y" "user.hello")
           (defn command (name)
             (first (filter (fn (command) (= (get command :name) name)) (commands))))
           (defn keys (name)
             (map (fn (key) (list (get key :table) (get key :keys)))
                  (get (command name) :keys)))"#,
        cx,
    );
    let described = |name: &str, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let commands = cx.global::<crate::commands::Commands>();
            format!("{:?}", commands.get(name).unwrap().description.to_string())
        })
    };

    // One of the editor's: what it says of itself, its names on the
    // command line, the shortest first, and its keys.
    assert_eq!(
        lisp(r#"(get (command "workspace.save") :description)"#, cx),
        described("workspace.save", cx)
    );
    assert_eq!(
        lisp(r#"(get (command "workspace.save") :ex)"#, cx),
        r#"("w" "write")"#
    );
    assert_eq!(
        lisp(
            r#"(member? '("normal" "<Space>w") (keys "workspace.save"))"#,
            cx
        ),
        "true"
    );
    assert_eq!(
        lisp(r#"(get (command "workspace.save") :engine)"#, cx),
        "false"
    );
    // Whether the command line completes an argument of it, and what.
    assert_eq!(
        lisp(
            r#"(map (fn (name) (get (command name) :argument))
                    '("workspace.save" "workspace.help" "workspace.split_right"))"#,
            cx
        ),
        "(file command nil)"
    );

    // One a program defined, with the keys it bound: the app's last.
    assert_eq!(
        lisp(r#"(command "user.hello")"#, cx),
        r#"(:name "user.hello" :description "Say hello" :ex nil :keys ((:table "normal" :keys "<Space>z") (:table "app" :keys "cmd-shift-y")) :argument nil :engine false)"#
    );

    // The vim engine's own say nothing of themselves, and have no name
    // on the command line.
    assert_eq!(
        lisp(
            r#"(let ((left (command "motion.left")))
                 (list (get left :engine) (get left :description) (get left :ex)))"#,
            cx
        ),
        "(true nil nil)"
    );
    assert_eq!(
        lisp(r#"(member? '("normal" "h") (keys "motion.left"))"#, cx),
        "true"
    );
    // Those that can be run by name come first, in the order of their
    // names; each command is there once.
    assert_eq!(
        lisp(
            r#"(let ((engine (map (fn (command) (get command :engine)) (commands))))
                 (= engine (append (filter not engine) (filter (fn (is) is) engine))))"#,
            cx
        ),
        "true"
    );
    assert_eq!(
        lisp(
            r#"(length (filter (fn (command) (= (get command :name) "user.hello")) (commands)))"#,
            cx
        ),
        "1"
    );
}

#[gpui::test]
fn the_picker_runs_a_command(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n"), ("b.txt", "b\n")]);
    let (ws, cx) = open_with(&[PICKER], &project, &["a.txt"], cx);
    lisp(
        r#"(defcommand "user.hello" "Play the xylophone" (fn () (message "hello")))
           (defn row-of (name)
             (first (filter (fn (row) (= (get row :label) name)) (picker-items))))"#,
        cx,
    );
    let panes = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.pane_infos(cx).len());
    let selected = |cx: &mut VisualTestContext| lisp("(get (picker-item) :label)", cx);

    // Every command is there, but the vim engine's own.
    cx.simulate_keystrokes("space :");
    cx.run_until_parked();
    assert!(shown("picker", cx));
    assert_eq!(lisp("(picker-source-name)", cx), "commands");
    assert_eq!(
        lisp(
            r#"(list (not (not (row-of "workspace.save"))) (row-of "motion.left")
                     (filter (fn (row) (get (get row :command) :engine)) (picker-items)))"#,
            cx
        ),
        "(true nil nil)"
    );
    // After its name: what it does, its name on the command line and
    // its keys.
    let said = lisp(r#"(get (row-of "workspace.save") :detail)"#, cx);
    let description = cx.update(|_, cx| {
        let commands = cx.global::<crate::commands::Commands>();
        commands.get("workspace.save").unwrap().description.clone()
    });
    assert!(
        said.starts_with(&format!("\"{description}  :w  ")),
        "{said}"
    );
    assert!(said.contains("  <Space>w"), "{said}");
    assert_eq!(
        lisp(r#"(get (row-of "user.hello") :detail)"#, cx),
        r#""Play the xylophone""#
    );

    // Found by its name, a few letters of it, and run.
    cx.simulate_input("wsplitright");
    cx.run_until_parked();
    assert_eq!(selected(cx), "\"workspace.split_right\"");
    assert_eq!(panes(cx), 1);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(!shown("picker", cx));
    assert_eq!(panes(cx), 2);

    // Found by what it does; not by its keys.
    cx.simulate_keystrokes("cmd-shift-p");
    cx.run_until_parked();
    assert_eq!(lisp("(picker-query)", cx), "\"\"");
    cx.simulate_input("<Space>w");
    cx.run_until_parked();
    assert_eq!(lisp("(picker-items)", cx), "nil");
    for _ in 0.."<Space>w".len() {
        cx.simulate_keystrokes("backspace");
    }
    cx.simulate_input("xylo");
    cx.run_until_parked();
    assert_eq!(selected(cx), "\"user.hello\"");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(message(&ws, cx), "hello");

    // A command with what is typed in its name comes before one that
    // only says it, which is there too.
    cx.simulate_keystrokes("space :");
    cx.run_until_parked();
    cx.simulate_input("split");
    cx.run_until_parked();
    assert_eq!(
        lisp(
            r#"(list (get (nth 0 (picker-items)) :label) (get (nth 1 (picker-items)) :label)
                     (not (not (row-of "workspace.markdown_preview"))))"#,
            cx
        ),
        r#"("workspace.split_down" "workspace.split_right" true)"#
    );
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();

    // One that takes a file is put on the command line, for the file to
    // be typed.
    let line = |cx: &mut VisualTestContext| {
        let vars = ws.read_with(cx, |ws, cx| ws.bar_vars(cx));
        let (_, value) = vars.iter().find(|(name, _)| *name == "cmdline").unwrap();
        value.to_string()
    };
    assert_eq!(line(cx), "nil");
    cx.simulate_keystrokes("space :");
    cx.run_until_parked();
    cx.simulate_input("workspace.edit");
    cx.run_until_parked();
    assert_eq!(selected(cx), "\"workspace.edit\"");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(!shown("picker", cx));
    assert_eq!(line(cx), "\":e \"");
    cx.simulate_input("b.txt");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(line(cx), "nil");
    assert_eq!(active_file(&ws, cx), Some(project.path("b.txt")));

    // One that opens the picker on something else does.
    cx.simulate_keystrokes("space :");
    cx.run_until_parked();
    cx.simulate_input("picker.files");
    cx.run_until_parked();
    assert_eq!(selected(cx), "\"picker.files\"");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(shown("picker", cx));
    assert_eq!(
        lisp("(list (picker-source-name) (picker-query))", cx),
        r#"(files "")"#
    );
    cx.simulate_input("a.t");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));
}

#[gpui::test]
fn programs_list_the_tabs_of_the_window(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n"), ("sub/b.txt", "b\n"), ("c.txt", "c\n")]);
    let (ws, cx) = open(&project, &["a.txt"], cx);
    let eval = |source: &str, cx: &mut VisualTestContext| eval_here(&ws, source, cx);
    let a = project.path("a.txt").display().to_string();

    // All a program is told of a tab.
    assert_eq!(
        eval("(tabs)", cx),
        format!(
            "((:pane 0 :tab 0 :shown true :focused true :path {a:?} :file \"a.txt\" \
             :scratch nil :terminal nil :panel nil :title \"a.txt\" :modified false :used 0))"
        )
    );

    // In the order of the tabs, each with how long ago it had the keys:
    // none since for the one being edited.
    let used = "(map (fn (tab) (list (get tab :file) (get tab :used))) (tabs))";
    ex_line("e sub/b.txt", cx);
    ex_line("e c.txt", cx);
    assert_eq!(
        eval(used, cx),
        r#"(("a.txt" 2) ("sub/b.txt" 1) ("c.txt" 0))"#
    );
    cx.simulate_keystrokes("g t");
    assert_eq!(
        eval(used, cx),
        r#"(("a.txt" 0) ("sub/b.txt" 2) ("c.txt" 1))"#
    );

    // Another pane: which pane and which tab of it, whether its pane
    // shows it, and whether it is the one being edited.
    let where_ = "(map (fn (tab)
                         (list (get tab :pane) (get tab :tab) (get tab :title)
                               (get tab :shown) (get tab :focused) (get tab :used)))
                       (tabs))";
    eval(r#"(run "workspace.split_right")"#, cx);
    assert_eq!(
        eval(where_, cx),
        r#"((0 0 "a.txt" true false 1) (0 1 "b.txt" false false 3) (0 2 "c.txt" false false 2) (1 0 "[No Name]" true true 0))"#
    );
    // A program at work in another pane does not use its tabs.
    eval(r#"(with-pane 0 (fn () (run "workspace.next_tab")))"#, cx);
    assert_eq!(
        eval(where_, cx),
        r#"((0 0 "a.txt" false false 1) (0 1 "b.txt" true false 3) (0 2 "c.txt" false false 2) (1 0 "[No Name]" true true 0))"#
    );

    // Text of a program's, a terminal, and changes not written.
    cx.simulate_keystrokes("i x escape");
    eval(r#"(open-scratch "notes" "hi")"#, cx);
    eval(r#"(open-terminal "cat" nil :split nil)"#, cx);
    assert_eq!(
        eval(
            "(map (fn (tab)
                    (list (get tab :title) (get tab :path) (get tab :scratch)
                          (not (not (get tab :terminal))) (get tab :modified) (get tab :used)))
                  (filter (fn (tab) (= (get tab :pane) 1)) (tabs)))",
            cx
        ),
        r#"(("[No Name]" nil nil false true 2) ("notes" nil "notes" false false 1) ("cat" nil nil true false 0))"#
    );
    assert_eq!(
        eval(
            "(= (get (first (filter (fn (tab) (get tab :terminal)) (tabs))) :terminal)
                (get (first (terminals)) :id))",
            cx
        ),
        "true"
    );

    // A tab shown by its pane and its place in it gets the keys.
    assert_eq!(eval("(show-tab 0 2)", cx), "true");
    assert_eq!(active_file(&ws, cx), Some(project.path("c.txt")));
    cx.simulate_keystrokes("shift-g");
    assert_eq!(cursor(&ws, cx), (1, 1));
    assert_eq!(
        eval(
            "(map (fn (tab) (get tab :title))
                  (filter (fn (tab) (< (get tab :used) 2)) (tabs)))",
            cx
        ),
        r#"("c.txt" "cat")"#
    );
    assert_eq!(eval("(show-tab 1 1)", cx), "true");
    assert_eq!(text(&ws, cx), "hi\n");
    // There is no such pane, or no such tab of it.
    assert_eq!(
        eval("(list (show-tab 2 0) (show-tab 0 3) (show-tab -1 0))", cx),
        "(false false false)"
    );
    assert_eq!(text(&ws, cx), "hi\n");

    // A tab closed is no longer there, and those after it are one less.
    eval(r#"(run "workspace.close_tab!")"#, cx);
    assert_eq!(
        eval(
            "(map (fn (tab) (list (get tab :title) (get tab :used))) (filter (fn (tab) (= (get tab :pane) 1)) (tabs)))",
            cx
        ),
        r#"(("[No Name]" 2) ("cat" 0))"#
    );
}

#[gpui::test]
fn the_picker_goes_to_a_tab(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a\n"), ("sub/b.txt", "b\n"), ("c.txt", "c\n")]);
    let (ws, cx) = open_with(&[PICKER], &project, &["a.txt"], cx);
    let rows = |cx: &mut VisualTestContext| {
        lisp(
            "(map (fn (row) (list (get row :label) (get row :detail))) (picker-items))",
            cx,
        )
    };
    ex_line("e sub/b.txt", cx);
    ex_line("e c.txt", cx);

    // The tab used last is first, the one being edited last: each as
    // it is called, then where its file is.
    cx.simulate_keystrokes("space ,");
    cx.run_until_parked();
    assert_eq!(lisp("(picker-source-name)", cx), "tabs");
    assert_eq!(rows(cx), r#"(("b.txt" "sub") ("a.txt" "") ("c.txt" ""))"#);
    // Enter at once is the tab before this one, and again the way back.
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(!shown("picker", cx));
    assert_eq!(active_file(&ws, cx), Some(project.path("sub/b.txt")));
    cx.simulate_keystrokes("space , enter");
    cx.run_until_parked();
    assert_eq!(active_file(&ws, cx), Some(project.path("c.txt")));
    // The keys are the editor's.
    cx.simulate_keystrokes("i x escape");
    assert_eq!(text(&ws, cx), "xc\n");

    // A tab of another pane, with changes not written: found by a few
    // letters, and its pane gets the keys.
    let panes = |cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            let infos = ws.pane_infos(cx).into_iter();
            infos.map(|info| info.focused).collect::<Vec<_>>()
        })
    };
    eval_here(&ws, r#"(run "workspace.split_right")"#, cx);
    assert_eq!(panes(cx), [false, true]);
    cx.simulate_keystrokes("space ,");
    cx.run_until_parked();
    assert_eq!(
        rows(cx),
        r#"(("● c.txt" "") ("b.txt" "sub") ("a.txt" "") ("[No Name]" ""))"#
    );
    cx.simulate_input("sb");
    cx.run_until_parked();
    assert_eq!(rows(cx), r#"(("b.txt" "sub"))"#);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(panes(cx), [true, false]);
    assert_eq!(active_file(&ws, cx), Some(project.path("sub/b.txt")));
}

#[gpui::test]
fn the_files_found_start_with_those_used_last(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        ("b.txt", "b\n"),
        ("sub/c.txt", "c\n"),
        ("sub/d.txt", "d\n"),
        ("e.txt", "e\n"),
    ]);
    let (ws, cx) = open_with(&[PICKER], &project, &["sub/d.txt"], cx);
    let rows = |cx: &mut VisualTestContext| {
        lisp(
            "(map (fn (row) (str (get row :detail) \"/\" (get row :label))) (picker-items))",
            cx,
        )
    };

    // One tab, the one being edited: the files as they are.
    cx.simulate_keystrokes("space f");
    cx.run_until_parked();
    assert_eq!(
        rows(cx),
        r#"("/a.txt" "/b.txt" "/e.txt" "sub/c.txt" "sub/d.txt")"#
    );
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();

    // The files of the other tabs come first, the one used last before
    // the others; the file being edited is where it was.
    ex_line("e b.txt", cx);
    ex_line("e sub/c.txt", cx);
    ex_line("e a.txt", cx);
    eval_here(&ws, r#"(open-scratch "notes" "hi")"#, cx);
    cx.simulate_keystrokes("g T");
    assert_eq!(active_file(&ws, cx), Some(project.path("a.txt")));
    cx.simulate_keystrokes("space f");
    cx.run_until_parked();
    assert_eq!(
        rows(cx),
        r#"("sub/c.txt" "/b.txt" "sub/d.txt" "/a.txt" "/e.txt")"#
    );
    // Enter at once opens the one used last, at its tab.
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(active_file(&ws, cx), Some(project.path("sub/c.txt")));
    assert_eq!(tab_titles(&ws, cx).len(), 5);

    // Once something is typed, the files are those it fits best.
    cx.simulate_keystrokes("space f");
    cx.run_until_parked();
    assert_eq!(
        rows(cx),
        r#"("/a.txt" "/b.txt" "sub/d.txt" "/e.txt" "sub/c.txt")"#
    );
    cx.simulate_input("txt");
    cx.run_until_parked();
    assert_eq!(
        rows(cx),
        r#"("/a.txt" "/b.txt" "/e.txt" "sub/c.txt" "sub/d.txt")"#
    );
    cx.simulate_keystrokes("backspace backspace backspace");
    cx.run_until_parked();
    assert_eq!(
        rows(cx),
        r#"("/a.txt" "/b.txt" "sub/d.txt" "/e.txt" "sub/c.txt")"#
    );
}

#[gpui::test]
fn the_picker_goes_back_to_what_it_was_on(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "foo one\nfoo two\nfoo three\nfoo four\n"),
        ("b.txt", "b\n"),
        ("sub/b.txt", "b\n"),
    ]);
    let (ws, cx) = open_with(&[PICKER], &project, &["a.txt"], cx);
    lisp(
        r#"(def asked nil)
           (picker-source 'pairs
             :search (fn (query give)
                       (set! asked (cons query asked))
                       (give (list (list :label (str query " 1"))
                                   (list :label (str query " 2"))))))
           (picker-source 'never
             :search (fn (query give) (set! asked (cons query asked))))"#,
        cx,
    );
    // What it picks from, what is typed, the row selected, how many rows
    // there are and whether it still looks for more.
    let on = |cx: &mut VisualTestContext| {
        lisp(
            "(list (picker-source-name) (picker-query) picker-selected
                   (length (picker-items)) picker-busy)",
            cx,
        )
    };
    let details = |cx: &mut VisualTestContext| {
        lisp("(map (fn (item) (get item :detail)) (picker-items))", cx)
    };

    // There is nothing to go back to yet.
    cx.simulate_keystrokes("space '");
    cx.run_until_parked();
    assert!(!shown("picker", cx));
    assert_eq!(message(&ws, cx), "No picker to go back to");

    // A search, put away with the third line it found selected.
    cx.simulate_keystrokes("space /");
    cx.run_until_parked();
    cx.simulate_input("foo");
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-n ctrl-n");
    cx.run_until_parked();
    assert_eq!(on(cx), r#"(search "foo" 2 4 false)"#);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!shown("picker", cx));

    // Gone back to, it is as it was, at once: a search waits a moment
    // before it looks, and this did not.
    cx.simulate_keystrokes("space '");
    cx.run_until_parked();
    assert!(shown("picker", cx));
    assert_eq!(on(cx), r#"(search "foo" 2 4 false)"#);
    assert_eq!(lisp("(get (picker-item) :detail)", cx), "\"a.txt:3\"");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(cursor(&ws, cx), (3, 1));

    // A row chosen is as good as the picker put away. What is typed now
    // goes after what was typed, and is looked for.
    cx.simulate_keystrokes("space '");
    cx.run_until_parked();
    assert_eq!(on(cx), r#"(search "foo" 2 4 false)"#);
    cx.simulate_input(" t");
    cx.run_until_parked();
    assert_eq!(on(cx), r#"(search "foo t" 2 4 true)"#);
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    assert_eq!(on(cx), r#"(search "foo t" 0 2 false)"#);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();

    // A source that looks is not asked again for what it found.
    ex_line("picker.pairs", cx);
    cx.simulate_input("ab");
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-n escape");
    cx.run_until_parked();
    assert_eq!(lisp("asked", cx), r#"("ab" "a" "")"#);
    ex_line("picker.resume", cx);
    assert_eq!(on(cx), r#"(pairs "ab" 1 2 false)"#);
    assert_eq!(lisp("(get (picker-item) :label)", cx), "\"ab 2\"");
    assert_eq!(lisp("asked", cx), r#"("ab" "a" "")"#);
    cx.simulate_input("c");
    cx.run_until_parked();
    assert_eq!(lisp("(first asked)", cx), "\"abc\"");
    assert_eq!(on(cx), r#"(pairs "abc" 0 2 false)"#);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    // Unless it was put away before it had found anything.
    ex_line("picker.never", cx);
    cx.simulate_input("q");
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    lisp("(set! asked nil)", cx);
    ex_line("picker.resume", cx);
    assert_eq!(on(cx), r#"(never "q" 0 0 true)"#);
    assert_eq!(lisp("asked", cx), r#"("q")"#);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();

    // A source that gives every row gives them again: a file made since
    // is there, and the row selected is the one that was, wherever it is
    // now.
    cx.simulate_keystrokes("space f");
    cx.run_until_parked();
    cx.simulate_input("b");
    cx.run_until_parked();
    assert_eq!(details(cx), r#"("" "sub")"#);
    cx.simulate_keystrokes("ctrl-n escape");
    cx.run_until_parked();
    fs::write(project.path("b"), "b\n").unwrap();
    cx.simulate_keystrokes("space '");
    cx.run_until_parked();
    assert_eq!(
        lisp("(map (fn (item) (get item :label)) (picker-items))", cx),
        r#"("b" "b.txt" "b.txt")"#
    );
    assert_eq!(on(cx), r#"(files "b" 2 3 false)"#);
    assert_eq!(lisp("(get (picker-item) :detail)", cx), "\"sub\"");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();

    // The list of projects is not gone back to: the files are.
    cx.simulate_keystrokes("space p");
    cx.run_until_parked();
    assert_eq!(lisp("(picker-source-name)", cx), "projects");
    cx.simulate_input("zz");
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.simulate_keystrokes("space '");
    cx.run_until_parked();
    assert_eq!(on(cx), r#"(files "b" 2 3 false)"#);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();

    // A row that is no longer there: the first one is selected.
    fs::remove_file(project.path("sub/b.txt")).unwrap();
    cx.simulate_keystrokes("space '");
    cx.run_until_parked();
    assert_eq!(on(cx), r#"(files "b" 0 2 false)"#);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();

    // Opened by its command, a source starts with nothing typed.
    cx.simulate_keystrokes("space f");
    cx.run_until_parked();
    assert_eq!(on(cx), r#"(files "" 0 3 false)"#);
}

/// Places that are no list to go through, as the symbols of a file are,
/// are there to go back to; so are those of the list.
#[gpui::test]
fn the_picker_goes_back_to_places(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.rs", "one\ntwo\nthree\n"), ("b.rs", "four\n")]);
    let (ws, cx) = open_with(&[PICKER], &project, &["a.rs"], cx);
    let labels =
        |cx: &mut VisualTestContext| lisp("(map (fn (item) (get item :label)) (picker-items))", cx);
    let places = format!(
        "(list (list :path {a:?} :file \"a.rs\" :line 1 :col 1 :text \"one\")
               (list :path {a:?} :file \"a.rs\" :line 3 :col 1 :text \"three\"))",
        a = project.path("a.rs").display().to_string(),
    );
    let places = cx.update(|_, cx| crate::script::eval(&places, cx).unwrap());
    cx.update(|window, cx| {
        ws.update(cx, |_, cx| {
            assert!(crate::script::run_hook(
                "locations",
                vec![places],
                window,
                cx
            ));
        })
    });
    cx.run_until_parked();
    assert_eq!(labels(cx), r#"("one" "three")"#);
    cx.simulate_keystrokes("ctrl-n");
    cx.run_until_parked();
    assert_eq!(lisp("picker-selected", cx), "1");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.simulate_keystrokes("space '");
    cx.run_until_parked();
    assert_eq!(labels(cx), r#"("one" "three")"#);
    assert_eq!(lisp("picker-selected", cx), "1");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();

    // A list to go through takes their place. Gone back to, the row
    // selected is the one that was, not the place gone to since: that
    // one is selected when the places of the list are asked for.
    say_places(
        &ws,
        "references",
        true,
        &[
            (project.path("a.rs"), 0, 0),
            (project.path("a.rs"), 1, 0),
            (project.path("b.rs"), 0, 0),
        ],
        cx,
    );
    cx.run_until_parked();
    assert_eq!(labels(cx), r#"("one" "two" "four")"#);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.simulate_keystrokes("] q ] q");
    cx.run_until_parked();
    assert_eq!(message(&ws, cx), "2 of 3 references: two");
    cx.simulate_keystrokes("space '");
    cx.run_until_parked();
    assert_eq!(labels(cx), r#"("one" "two" "four")"#);
    assert_eq!(lisp("picker-selected", cx), "0");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.simulate_keystrokes("space x");
    cx.run_until_parked();
    assert_eq!(labels(cx), r#"("one" "two" "four")"#);
    assert_eq!(lisp("picker-selected", cx), "1");
}

#[gpui::test]
fn each_project_has_its_own_picker_to_go_back_to(cx: &mut TestAppContext) {
    let a = Project::new(&[("a.txt", "a\n"), ("ab.txt", "a\n")]);
    let b = Project::new(&[("b.txt", "b\n")]);
    let state = Project::new(&[]);
    let mut windows = open_projects(&[&a, &b], state.path("projects"), cx);
    let (ws_b, mut cx_b) = windows.pop().unwrap();
    let (ws_a, mut cx_a) = windows.pop().unwrap();
    assert_eq!(ws_a.read_with(&cx_a, |ws, _| ws.root().to_path_buf()), a.0);
    lisp(&program(PICKER), &mut cx_a);
    let on = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        lisp(
            "(list (picker-source-name) (picker-query)
                   (map (fn (item) (get item :label)) (picker-items)))",
            cx,
        )
    };

    ex_line("picker.files", &mut cx_a);
    cx_a.simulate_input("ab");
    assert_eq!(on(&mut cx_a), r#"(files "ab" ("ab.txt"))"#);
    cx_a.simulate_keystrokes("escape");
    cx_a.run_until_parked();

    // The other project's window has had no picker.
    ex_line("picker.resume", &mut cx_b);
    assert!(!shown("picker", &mut cx_b));
    assert_eq!(message(&ws_b, &mut cx_b), "No picker to go back to");
    ex_line("picker.files", &mut cx_b);
    cx_b.simulate_input("b");
    assert_eq!(on(&mut cx_b), r#"(files "b" ("b.txt"))"#);
    cx_b.simulate_keystrokes("escape");
    cx_b.run_until_parked();

    // Each goes back to its own.
    ex_line("picker.resume", &mut cx_a);
    assert!(shown("picker", &mut cx_a));
    assert_eq!(on(&mut cx_a), r#"(files "ab" ("ab.txt"))"#);
    cx_a.simulate_keystrokes("escape");
    cx_a.run_until_parked();
    ex_line("picker.resume", &mut cx_b);
    assert!(shown("picker", &mut cx_b));
    assert_eq!(on(&mut cx_b), r#"(files "b" ("b.txt"))"#);
}

#[gpui::test]
fn the_picker_lists_places_that_stay_to_go_through(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.rs", "one\ntwo\nthree\n"), ("b.rs", "four\n")]);
    let (ws, cx) = open_with(&[PICKER], &project, &["a.rs"], cx);
    let (a, b) = (project.path("a.rs"), project.path("b.rs"));

    // The references to a name come up in the picker, where they are
    // before what they say.
    let places = [(a.clone(), 1, 0), (a.clone(), 2, 0), (b.clone(), 0, 0)];
    say_places(&ws, "references", true, &places, cx);
    assert!(shown("picker", cx));
    assert_eq!(lisp("(picker-source-name)", cx), "locations");
    assert_eq!(
        lisp("(map (fn (item) (get item :detail)) (picker-items))", cx),
        r#"("a.rs:2" "a.rs:3" "b.rs:1")"#
    );
    // Each is told which of the list it is.
    assert_eq!(
        lisp("(map (fn (item) (get item :index)) (picker-items))", cx),
        "(0 1 2)"
    );
    cx.simulate_input("thr");
    cx.run_until_parked();
    assert_eq!(
        lisp("(map (fn (item) (get item :label)) (picker-items))", cx),
        r#"("three")"#
    );
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(cursor(&ws, cx), (3, 1));

    // And they are a list to go through, from the place chosen.
    assert_eq!(message(&ws, cx), "2 of 3 references: three");
    cx.simulate_keystrokes("] q");
    assert_eq!(active_file(&ws, cx), Some(b.clone()));
    assert_eq!(message(&ws, cx), "3 of 3 references: four");

    // The list comes up again with the place gone to last selected.
    cx.simulate_keystrokes("space x");
    cx.run_until_parked();
    assert_eq!(lisp("(length (picker-items))", cx), "3");
    assert_eq!(lisp("picker-selected", cx), "2");
    cx.simulate_keystrokes("ctrl-p enter");
    cx.run_until_parked();
    assert_eq!(active_file(&ws, cx), Some(a.clone()));
    assert_eq!(cursor(&ws, cx), (3, 1));
    assert_eq!(message(&ws, cx), "2 of 3 references: three");

    // The symbols of a file are chosen among the same way, and are no
    // list: the one there was stays.
    say_places(
        &ws,
        "symbols",
        false,
        &[(a.clone(), 0, 0), (b.clone(), 0, 0)],
        cx,
    );
    assert_eq!(
        lisp("(map (fn (item) (get item :index)) (picker-items))", cx),
        "(nil nil)"
    );
    cx.simulate_keystrokes("ctrl-n enter");
    cx.run_until_parked();
    assert_eq!(active_file(&ws, cx), Some(b));
    cx.simulate_keystrokes("space x");
    cx.run_until_parked();
    assert_eq!(
        lisp("(list (length (picker-items)) picker-selected)", cx),
        "(3 1)"
    );
}

#[gpui::test]
fn programs_keep_lists_of_places_to_go_through(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.rs", "one\ntwo\n  three\n"), ("sub/b.rs", "four\n")]);
    let (ws, cx) = open(&project, &["a.rs"], cx);
    let eval = |source: &str, cx: &mut VisualTestContext| eval_in(&ws, source, cx);
    let b = project.path("sub/b.rs").display().to_string();

    // Told each time the list is another, or another place is gone to.
    lisp("(def told 0)", cx);
    lisp(
        "(add-hook 'locations-changed (fn () (set! told (+ told 1))))",
        cx,
    );
    assert_eq!(eval("(locations)", cx), "nil");
    assert_eq!(eval("(location-go 0)", cx), "false");

    // A place is a path and a line: the rest is found, or kept as given.
    let places = format!(
        "(list (list :path \"a.rs\" :line 3 :severity 'error) \
               (list :path {b:?} :line 1 :col 2 :text \"said\" :file \"x\" :index 7))"
    );
    assert_eq!(
        eval(&format!("(set-locations {places} :title \"mine\")"), cx),
        "2"
    );
    assert_eq!(lisp("told", cx), "1");
    assert_eq!(cursor(&ws, cx), (1, 1));
    let field = |name: &str, cx: &mut VisualTestContext| {
        eval_in(&ws, &format!("(get (locations) {name})"), cx)
    };
    assert_eq!(field(":title", cx), "\"mine\"");
    assert_eq!(field(":index", cx), "nil");
    assert_eq!(field(":count", cx), "2");
    assert_eq!(field(":list", cx), "1");
    assert_eq!(field(":lists", cx), "1");
    let a = project.path("a.rs").display().to_string();
    assert_eq!(
        eval("(first (get (locations) :places))", cx),
        format!(
            "(:path {a:?} :file \"a.rs\" :line 3 :col 1 :text \"three\" :severity error :index 0)"
        )
    );
    assert_eq!(
        eval("(nth 1 (get (locations) :places))", cx),
        format!("(:path {b:?} :file \"sub/b.rs\" :line 1 :col 2 :text \"said\" :index 1)")
    );

    // Going to a place by its number, as the commands do.
    assert_eq!(eval("(location-go 1)", cx), "true");
    assert_eq!(active_file(&ws, cx), Some(project.path("sub/b.rs")));
    assert_eq!(cursor(&ws, cx), (1, 2));
    assert_eq!(field(":index", cx), "1");
    assert_eq!(lisp("told", cx), "2");
    assert_eq!(eval("(location-go 2)", cx), "false");
    assert_eq!(lisp("told", cx), "2");
    cx.simulate_keystrokes("[ q");
    // With no column, the start of the line.
    assert_eq!(cursor(&ws, cx), (3, 1));
    assert_eq!(message(&ws, cx), "1 of 2 mine: three");
    assert_eq!(lisp("told", cx), "3");
    // At its end already, nothing changed.
    cx.simulate_keystrokes("[ q");
    assert_eq!(lisp("told", cx), "3");

    // The places are read back where they are now. Typing tells no one.
    cx.simulate_keystrokes("g g shift-o x x escape");
    assert_eq!(lisp("told", cx), "3");
    assert_eq!(
        eval("(get (first (get (locations) :places)) :line)", cx),
        "4"
    );

    // Put in again under its name, the list is the same one, and the
    // place gone to last still is if it is there.
    let again = "(list (list :path \"a.rs\" :line 1 :text \"new\") \
                       (list :path \"a.rs\" :line 4 :text \"three\"))";
    assert_eq!(
        eval(
            &format!("(set-locations {again} :title \"mine\" :replace true)"),
            cx
        ),
        "2"
    );
    assert_eq!(lisp("told", cx), "4");
    assert_eq!(field(":lists", cx), "1");
    assert_eq!(field(":index", cx), "1");
    // Under another name, or not to replace, it is one more.
    eval(&format!("(set-locations {again} :replace true)"), cx);
    assert_eq!(field(":title", cx), "\"places\"");
    assert_eq!(field(":lists", cx), "2");
    eval(&format!("(set-locations {again})"), cx);
    assert_eq!(field(":lists", cx), "3");
    assert_eq!(lisp("told", cx), "6");
    ex_line("colder", cx);
    assert_eq!(lisp("told", cx), "7");
    assert_eq!(field(":list", cx), "2");
    ex_line("colder", cx);
    ex_line("colder", cx);
    assert_eq!(lisp("told", cx), "8");
    assert_eq!(field(":title", cx), "\"mine\"");

    // What is no place is the program's mistake.
    for (wrong, said) in [
        ("(list (list :line 3))", "a place needs a :path and a :line"),
        (
            "(list (list :path \"a.rs\"))",
            "a place needs a :path and a :line",
        ),
        (
            "(list (list :path \"a.rs\" :line 0))",
            "expected a line from 1, got 0",
        ),
        (
            "(list (list :path \"a.rs\" :line 1 :col 0))",
            "expected a column from 1, got 0",
        ),
        ("(list \"a.rs\")", "expected a list"),
        ("nil :name \"x\"", "expected :title or :replace"),
    ] {
        let message = eval(&format!("(set-locations {wrong})"), cx);
        assert!(message.contains(said), "{wrong}: {message}");
    }
    assert_eq!(field(":lists", cx), "3");
    assert!(eval("(location-go -1)", cx).contains("expected which place"));
}

#[gpui::test]
fn the_picker_makes_lists_of_places(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.rs", "a needle\nnothing\nthe needle again\n"),
        ("b.rs", "one more needle\n"),
    ]);
    let (ws, cx) = open_with(&[PICKER], &project, &["a.rs"], cx);

    // With no list there is nothing to choose among.
    cx.simulate_keystrokes("space x");
    cx.run_until_parked();
    assert!(!shown("picker", cx));
    assert_eq!(message(&ws, cx), "There is no list of places");

    // ctrl-q on what a search found: the lines are a list to go through,
    // and the one selected is gone to.
    cx.simulate_keystrokes("space /");
    cx.run_until_parked();
    cx.simulate_input("needle");
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    assert_eq!(lisp("(length (picker-items))", cx), "3");
    cx.simulate_keystrokes("ctrl-n ctrl-q");
    cx.run_until_parked();
    assert!(!shown("picker", cx));
    assert_eq!(message(&ws, cx), "2 of 3 grep needle: the needle again");
    assert_eq!(active_file(&ws, cx), Some(project.path("a.rs")));
    assert_eq!(cursor(&ws, cx), (3, 5));
    cx.simulate_keystrokes("] q");
    assert_eq!(active_file(&ws, cx), Some(project.path("b.rs")));
    assert_eq!(cursor(&ws, cx), (1, 10));
    let listed = eval_in(
        &ws,
        "(list (get (locations) :title) (get (locations) :count))",
        cx,
    );
    assert_eq!(listed, r#"("grep needle" 3)"#);

    // Enter on a line found opens it, and leaves the list as it is.
    cx.simulate_keystrokes("space /");
    cx.run_until_parked();
    cx.simulate_input("nothing");
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(cursor(&ws, cx), (2, 1));
    assert_eq!(eval_in(&ws, "(get (locations) :lists)", cx), "1");

    // Rows that are no places are no list.
    cx.simulate_keystrokes("space f");
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-q");
    cx.run_until_parked();
    assert!(shown("picker", cx));
    assert_eq!(message(&ws, cx), "These rows are no places to go through");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();

    // What the language servers say of every file is a list of its own,
    // the errors first, and the same list each time it is asked for.
    cx.simulate_keystrokes("space shift-x");
    cx.run_until_parked();
    assert!(!shown("picker", cx));
    assert_eq!(message(&ws, cx), "The language servers have nothing to say");
    let a = project.path("a.rs").display().to_string();
    lisp(
        &format!(
            "(def all-diagnostics
               (fn () (list (list :path {a:?} :file \"a.rs\" :line 2 :col 1 :text \"unused\"
                                  :severity 'warning :source \"rustc\" :code nil)
                            (list :path {a:?} :file \"a.rs\" :line 3 :col 5 :text \"wrong\"
                                  :severity 'error :source \"rustc\" :code \"E1\"))))"
        ),
        cx,
    );
    cx.simulate_keystrokes("space shift-x");
    cx.run_until_parked();
    assert!(shown("picker", cx));
    assert_eq!(
        lisp("(map (fn (item) (get item :label)) (picker-items))", cx),
        r#"("wrong" "unused")"#
    );
    cx.simulate_keystrokes("ctrl-n enter");
    cx.run_until_parked();
    assert_eq!(cursor(&ws, cx), (2, 1));
    assert_eq!(message(&ws, cx), "2 of 2 diagnostics: unused");
    assert_eq!(
        eval_in(&ws, "(get (nth 1 (get (locations) :places)) :severity)", cx),
        "warning"
    );
    cx.simulate_keystrokes("space shift-x");
    cx.run_until_parked();
    assert_eq!(lisp("picker-selected", cx), "1");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    let listed = eval_in(
        &ws,
        "(list (get (locations) :title) (get (locations) :lists))",
        cx,
    );
    assert_eq!(listed, r#"("diagnostics" 2)"#);
}

#[gpui::test]
fn make_lists_where_the_build_went_wrong(cx: &mut TestAppContext) {
    // A build that says what gcc, rustc and tsc would, and of a file
    // that is not there.
    let said = "cc -c src/a.c
src/a.c:2:10: error: use of undeclared identifier 'x'
src/gone.c:1:1: error: not there
error: expected `;`, found `}`
 --> src/main.rs:2:14
  |
2 |     let x = 5
  |              ^ help: add `;` here
src/a.ts(3,1): error TS1: wrong
";
    let project = Project::new(&[
        ("src/a.c", "int main() {\n  return x;\n}\n"),
        ("src/main.rs", "fn main() {\n    let x = 5\n}\n"),
        ("src/a.ts", "a\nb\nc\n"),
        ("build.sh", &format!("cat <<'END'\n{said}END\nexit 1\n")),
    ]);
    let (ws, cx) = open_with(&[MAKE], &project, &["src/a.ts"], cx);
    let built = |start: &str, cx: &mut VisualTestContext| {
        let done = wait_for(cx, |cx| message(&ws, cx).starts_with(start));
        assert!(done, "{}", message(&ws, cx));
        message(&ws, cx)
    };
    ex_line("make.output", cx);
    assert_eq!(message(&ws, cx), "make: nothing was built yet");

    // The places the build names are a list, and the first is gone to.
    lisp("(set! command \"sh build.sh\")", cx);
    ex_line("make", cx);
    assert_eq!(
        built("1 of 3", cx),
        "1 of 3 errors: error: use of undeclared identifier 'x'"
    );
    assert_eq!(active_file(&ws, cx), Some(project.path("src/a.c")));
    assert_eq!(cursor(&ws, cx), (2, 10));
    // A line that only names a place is about the error before it.
    cx.simulate_keystrokes("] q");
    assert_eq!(
        message(&ws, cx),
        "2 of 3 errors: error: expected `;`, found `}`"
    );
    assert_eq!(active_file(&ws, cx), Some(project.path("src/main.rs")));
    // rustc points after the last char, where the cursor cannot be.
    assert_eq!(cursor(&ws, cx), (2, 13));
    cx.simulate_keystrokes("] q");
    assert_eq!(message(&ws, cx), "3 of 3 errors: error TS1: wrong");
    assert_eq!(cursor(&ws, cx), (3, 1));
    cx.simulate_keystrokes("[ q");

    // Built again, the list is the same one, and the place it was on
    // is the one gone to if the build still names it.
    cx.simulate_keystrokes("g g");
    ex_line("make", cx);
    built("2 of 3", cx);
    assert_eq!(cursor(&ws, cx), (2, 13));
    assert_eq!(eval_in(&ws, "(get (locations) :lists)", cx), "1");

    // Everything it said is there to read.
    ex_line("make.output", cx);
    assert_eq!(text(&ws, cx), said);
    ex_line("q", cx);

    // A command given is run this once. One that names no place leaves
    // the list as it is, and says how it went.
    ex_line("make true", cx);
    built("make: done", cx);
    ex_line("make echo no; false", cx);
    assert_eq!(
        built("make: echo", cx),
        "make: echo no; false failed, and names no place: :make.output"
    );
    assert_eq!(eval_in(&ws, "(get (locations) :count)", cx), "3");
    ex_line("make.output", cx);
    assert_eq!(text(&ws, cx), "no\n");
    assert_eq!(lisp("command", cx), "\"sh build.sh\"");
}

#[gpui::test]
fn a_place_is_said_by_its_line_as_the_tab_has_it(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.rs", "one\ntwo\nthree\n"), ("b.rs", "uno\ndos\n")]);
    let (ws, cx) = open(&project, &["a.rs"], cx);
    let (a, b) = (project.path("a.rs"), project.path("b.rs"));
    // A line put in and not written. The server counts in the text of
    // the tab, so the line a place is said by is the tab's, not the
    // one of that number on disk.
    cx.simulate_keystrokes("shift-o n e w escape");
    say_places(&ws, "references", true, &[(a, 2, 0), (b, 1, 0)], cx);
    assert_eq!(message(&ws, cx), "1 of 2 references: two");
    assert_eq!(cursor(&ws, cx), (3, 1));
    // A file that is not open is said as it is on disk.
    cx.simulate_keystrokes("] q");
    assert_eq!(message(&ws, cx), "2 of 2 references: dos");

    // The same for a place a program lists and gives no text of.
    let listed = "(set-locations (list (list :path \"a.rs\" :line 1)))";
    assert_eq!(eval_in(&ws, listed, cx), "1");
    let said = "(get (first (get (locations) :places)) :text)";
    assert_eq!(eval_in(&ws, said, cx), "\"new\"");
}

#[gpui::test]
fn the_diagnostics_listed_are_where_the_text_went(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.rs", "one\ntwo\nthree\n"), ("b.rs", "uno\ndos\n")]);
    let (ws, cx) = open(&project, &["a.rs"], cx);
    let (a, b) = (project.path("a.rs"), project.path("b.rs"));
    // A server says something of a line of each file: the third of the
    // one in a tab, the second of the one that is not open.
    let said = |path: &std::path::Path, line: u32, message: &str, cx: &mut VisualTestContext| {
        let at = lsp_types::Position::new(line, 1);
        let diagnostic = lsp_types::Diagnostic {
            range: lsp_types::Range::new(at, at),
            message: message.into(),
            ..Default::default()
        };
        let store = ws.read_with(cx, |ws, _| ws.lsp());
        store.update(cx, |store, cx| {
            store.say_diagnostics(path, vec![diagnostic], cx)
        });
        cx.run_until_parked();
    };
    said(&a, 2, "wrong", cx);
    said(&b, 1, "mal", cx);
    let listed = "(map (fn (d) (list (get d :file) (get d :line) (get d :col) (get d :text))) \
                  (all-diagnostics))";
    assert_eq!(
        eval_in(&ws, listed, cx),
        r#"(("a.rs" 3 2 "wrong") ("b.rs" 2 2 "mal"))"#
    );

    // Lines put in above it and not written: the server has not said
    // anything since, and the tab's is where its text went.
    cx.simulate_keystrokes("g g shift-o x escape shift-o y escape");
    assert_eq!(
        eval_in(&ws, listed, cx),
        r#"(("a.rs" 5 2 "wrong") ("b.rs" 2 2 "mal"))"#
    );
    // What the server says next is as it says it.
    said(&a, 0, "other", cx);
    assert_eq!(
        eval_in(&ws, listed, cx),
        r#"(("a.rs" 1 2 "other") ("b.rs" 2 2 "mal"))"#
    );
}

/// Code of another language in a file, as a block of Rust in a Markdown
/// file, is of its own language: for comments, for text objects, for
/// programs that ask, and for the colors of a text.
#[gpui::test]
fn code_in_a_file_is_of_its_own_language(cx: &mut TestAppContext) {
    let file = "# Title\n\nsome text\n\n```rust\nfn a() {}\n\nfn b() {}\n```\n";
    let project = Project::new(&[("a.md", file)]);
    let (ws, cx) = open(&project, &["a.md"], cx);
    let eval = |source: &str, cx: &mut VisualTestContext| eval_here(&ws, source, cx);

    // In the text of the file: Markdown has no line comments.
    cx.simulate_keystrokes("2 j");
    assert_eq!(eval("(language-at)", cx), r#""markdown""#);
    cx.simulate_keystrokes("g c c");
    assert_eq!(text(&ws, cx), file);

    // In the block.
    cx.simulate_keystrokes("3 j");
    assert_eq!(cursor(&ws, cx), (6, 1));
    assert_eq!(eval("(language-at)", cx), r#""rust""#);
    assert_eq!(eval("(buffer-language)", cx), r#""markdown""#);
    cx.simulate_keystrokes("g c c");
    assert_eq!(text(&ws, cx), file.replace("fn a", "// fn a"));
    cx.simulate_keystrokes("g c c");
    assert_eq!(text(&ws, cx), file);
    // At a place: the text, the line that starts the block, the code.
    assert_eq!(eval("(language-at 3 1)", cx), r#""markdown""#);
    assert_eq!(eval("(language-at 5 1)", cx), r#""markdown""#);
    assert_eq!(eval("(language-at 8 4)", cx), r#""rust""#);
    assert!(eval("(language-at 3)", cx).contains("a line and a column"));

    // The next function, and the function as a text object.
    cx.simulate_keystrokes("g g ] f");
    assert_eq!(cursor(&ws, cx), (6, 1));
    cx.simulate_keystrokes("] f");
    assert_eq!(cursor(&ws, cx), (8, 1));
    cx.simulate_keystrokes("d a f");
    assert_eq!(text(&ws, cx), file.replace("fn b() {}\n", ""));
    // Right after the change, the code is still code.
    assert_eq!(eval("(language-at 6 1)", cx), r#""rust""#);

    // The colors of a text: `fn` in the block has the color it has in
    // a Rust file. What Rust gives no color has the color of a block.
    let block = eval(
        "(car (cdr (highlight \"```rust\nfn a() {}\n```\" \"markdown\")))",
        cx,
    );
    let rust = eval("(car (highlight \"fn a() {}\" \"rust\"))", cx);
    let (keyword, _) = rust.split_once(')').unwrap();
    assert!(keyword.starts_with("((0 2 \"#"), "{rust}");
    assert!(block.starts_with(keyword), "{block}");
    let plain = eval(
        "(car (cdr (highlight \"```\nfn a() {}\n```\" \"markdown\")))",
        cx,
    );
    assert!(!plain.starts_with(keyword), "{plain}");
}

/// The `injections` option: without it, all of a file is of its one
/// language.
#[gpui::test]
fn code_in_a_file_can_be_left_as_the_text_of_the_file(cx: &mut TestAppContext) {
    let file = "# Title\n\n```rust\nfn a() {}\n\nfn b() {}\n```\n";
    let project = Project::new(&[("a.md", file), ("b.md", file)]);
    let (ws, cx) = open(&project, &["a.md", "b.md"], cx);
    let eval = |source: &str, cx: &mut VisualTestContext| eval_here(&ws, source, cx);
    let up = active_file(&ws, cx);
    assert_eq!(eval("(language-at 4 1)", cx), r#""rust""#);

    // This tab's own: the block is Markdown's text. No comments, no
    // functions to go to.
    eval("(set-buffer-option 'injections false)", cx);
    assert_eq!(eval("(language-at 4 1)", cx), r#""markdown""#);
    cx.simulate_keystrokes("g g 3 j g c c");
    assert_eq!(text(&ws, cx), file);
    cx.simulate_keystrokes("g g ] f");
    assert_eq!(cursor(&ws, cx), (1, 1));
    // And code again.
    eval("(set-buffer-option 'injections true)", cx);
    assert_eq!(eval("(language-at 4 1)", cx), r#""rust""#);
    cx.simulate_keystrokes("] f");
    assert_eq!(cursor(&ws, cx), (4, 1));

    // For every tab; a tab's own value is over it.
    eval("(set-option 'injections false)", cx);
    assert_eq!(eval("(language-at 4 1)", cx), r#""rust""#);
    eval("(reset-buffer-option 'injections)", cx);
    assert_eq!(eval("(language-at 4 1)", cx), r#""markdown""#);
    cx.simulate_keystrokes("g c c");
    assert_eq!(text(&ws, cx), file);
    // The other tab too.
    cx.simulate_keystrokes("g t");
    assert_ne!(active_file(&ws, cx), up);
    assert_eq!(eval("(language-at 4 1)", cx), r#""markdown""#);
    eval("(set-option 'injections true)", cx);
    assert_eq!(eval("(language-at 4 1)", cx), r#""rust""#);
    cx.simulate_keystrokes("g g 3 j g c c");
    assert_eq!(text(&ws, cx), file.replace("fn a", "// fn a"));
}
