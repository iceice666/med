//! What rust-analyzer alone is asked, against a real rust-analyzer: what
//! a macro comes to, the page that tells of a name, where a module is
//! declared, the `Cargo.toml` of a file, what can be run at a place, and
//! code of one shape made into code of another.
//!
//! Its own binary with `harness = false`, as `lsp.rs` is and for the same
//! reason. It is skipped where no rust-analyzer runs, even with
//! MED_TEST_REQUIRE_TOOLS set: a rustup with no such component has a
//! `rust-analyzer` on PATH that only says so.

use gpui::{AppContext as _, AsyncApp, Entity};
use med::commands::{Commands, Handler};
use med::editor::{Editor, EditorEvent};
use med::lsp::LspStore;
use med_vim::Key;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

const MANIFEST: &str = "\
[package]
name = \"med-probe\"
version = \"0.1.0\"
edition = \"2021\"
";

const MAIN: &str = "\
mod part;

macro_rules! twice {
    ($e:expr) => {
        $e + $e
    };
}

fn main() {
    let x = twice!(part::one());
    println!(\"{x}\");
}
";

const PART: &str = "\
pub fn one() -> i32 {
    1
}

pub fn uno() -> i32 {
    1
}

#[cfg(test)]
mod tests {
    #[test]
    fn it_is_one() {
        assert_eq!(super::one(), 1);
    }
}
";

/// Whether `program --version` runs and says it went well.
fn runs(program: &str) -> bool {
    let output = std::process::Command::new(program)
        .arg("--version")
        .output();
    output.is_ok_and(|output| output.status.success())
}

/// What the editors asked the window to do, in words.
type Done = Rc<RefCell<Vec<String>>>;

fn run(editor: &Entity<Editor>, cx: &mut AsyncApp, name: &str) {
    editor.update(cx, |editor, cx| {
        let Some(Handler::Editor(run)) = cx.global::<Commands>().handler(name) else {
            panic!("{name} is not a command of the editor's");
        };
        run(editor, &Default::default(), cx);
    });
}

/// Put the cursor at the first `needle` of the text, `into` characters in.
fn go_to(editor: &Entity<Editor>, cx: &mut AsyncApp, needle: &str, into: usize) {
    editor.update(cx, |editor, cx| {
        let offset = editor.buf.text().find(needle).expect("the text has it") + into;
        editor.goto_offset(offset, cx);
    });
}

/// Run `command` again and again, for as long as rust-analyzer may take to
/// read the project, until something done has `wanted` in it: that thing.
async fn until(
    editor: &Entity<Editor>,
    done: &Done,
    cx: &mut AsyncApp,
    command: &str,
    wanted: &str,
) -> Result<String, String> {
    for _ in 0..120 {
        done.borrow_mut().clear();
        run(editor, cx, command);
        for _ in 0..10 {
            let found = done.borrow().iter().find(|d| d.contains(wanted)).cloned();
            if let Some(found) = found {
                return Ok(found);
            }
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        }
    }
    Err(format!(
        "{command} did not come to {wanted:?}: {:?}",
        done.borrow()
    ))
}

async fn scenario(
    main: Entity<Editor>,
    part: Entity<Editor>,
    done: Done,
    store: Entity<LspStore>,
    dir: PathBuf,
    cx: &mut AsyncApp,
) -> Result<(), String> {
    // 1. Where the module of `part.rs` is declared: the `mod part;` at
    //    the top of `main.rs`. Asked until the project is read.
    let found = until(&part, &done, cx, "editor.parent_module", "opened main.rs").await?;
    if found != "opened main.rs at 0:4" {
        return Err(format!("the module is declared at: {found}"));
    }
    println!("ok  parent module: {found}");

    // 2. The Cargo.toml of the file's crate.
    let found = until(
        &part,
        &done,
        cx,
        "editor.open_cargo_toml",
        "opened Cargo.toml",
    )
    .await?;
    println!("ok  Cargo.toml: {found}");

    // 3. What the macro under the cursor comes to, as Rust code.
    go_to(&main, cx, "twice!(part", 0);
    let found = until(&main, &done, cx, "editor.expand_macro", "macro expansion").await?;
    // rust-analyzer names the macro as it is used, and may put what it
    // was given in brackets.
    let named = "macro expansion as Some(\"rust\"): // What the macro twice! comes to.";
    if !found.starts_with(named) || found.matches("part::one()").count() != 2 {
        return Err(format!("the macro came to: {found}"));
    }
    println!("ok  macro expansion");

    // 4. The page that tells of the function under the cursor.
    go_to(&part, cx, "one()", 0);
    let found = until(&part, &done, cx, "editor.open_docs", "browsed ").await?;
    if !found.starts_with("browsed https://") || !found.ends_with("fn.one.html") {
        return Err(format!("the page of the function: {found}"));
    }
    println!("ok  external docs: {found}");

    // 5. What can be run in a test: the test itself among the rest, and
    //    chosen, it is a cargo command from the crate's directory.
    go_to(&part, cx, "assert_eq", 0);
    let mut titles = Vec::new();
    for _ in 0..200 {
        run(&part, cx, "editor.runnables");
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
        titles = part.read_with(cx, |e, _| e.code_action_titles());
        if titles.iter().any(|title| title.contains("it_is_one")) {
            break;
        }
        part.update(cx, |editor, cx| editor.press(Key::Esc, cx));
    }
    let Some(test) = titles.iter().position(|t| t.contains("it_is_one")) else {
        return Err(format!("the test is not among what can be run: {titles:?}"));
    };
    done.borrow_mut().clear();
    part.update(cx, |editor, cx| {
        for _ in 0..test {
            editor.press(Key::Char('j'), cx);
        }
        editor.press(Key::Enter, cx);
    });
    let ran = done.borrow().first().cloned().unwrap_or_default();
    let from = format!("in Some({dir:?})");
    // After what rust-analyzer has in the environment, if anything.
    if !ran.contains(" cargo test ") || !ran.contains("it_is_one") || !ran.ends_with(&from) {
        return Err(format!("what was run: {ran:?}, wanted to end in {from}"));
    }
    println!("ok  runnables: {titles:?}");
    println!("    {ran}");

    // 6. It reads the project again when told to, and is none the worse.
    done.borrow_mut().clear();
    run(&part, cx, "editor.reload_project");
    if done.borrow().first().map(String::as_str)
        != Some("said: rust-analyzer reads the project again")
    {
        return Err(format!("told to read again: {:?}", done.borrow()));
    }
    // From the top of the file again: in the test, the module is `tests`.
    go_to(&part, cx, "pub fn one", 0);
    let found = until(&part, &done, cx, "editor.parent_module", "opened main.rs").await?;
    let path = part.read_with(cx, |e, _| e.path.clone()).unwrap();
    let status = store.read_with(cx, |store, _| store.status(&path));
    println!("ok  project read again ({found}); status {status:?}");

    // 7. Code of one shape made into another: every call of `one` into
    //    a call of `uno`, in both files, each named as it can be where it
    //    is. The call a macro uses twice is said twice.
    let ssr = |rule: &str, selected: bool, cx: &mut AsyncApp| {
        done.borrow_mut().clear();
        part.update(cx, |editor, cx| {
            let Some(Handler::Editor(run)) = cx.global::<Commands>().handler("editor.ssr") else {
                panic!("editor.ssr is not a command of the editor's");
            };
            let args = med::commands::Args {
                arg: rule.to_string(),
                bang: selected,
                ..Default::default()
            };
            run(editor, &args, cx);
        })
    };
    let answered = async |cx: &mut AsyncApp| {
        for _ in 0..400 {
            if let Some(answer) = done.borrow().first().cloned() {
                return Ok(answer);
            }
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        }
        Err("rust-analyzer did not answer the rule".to_string())
    };
    // While rust-analyzer reads the project again (6), it gives up what it
    // is asked and says that the content was modified: it is asked again.
    let ruled = async |rule: &str, selected: bool, cx: &mut AsyncApp| {
        for _ in 0..50 {
            ssr(rule, selected, cx);
            let answer = answered(cx).await?;
            if !answer.contains("content modified") {
                return Ok(answer);
            }
            println!("    asked again, {rule}: {answer}");
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
        }
        Err(format!("rust-analyzer gave up the rule {rule} each time"))
    };
    let everywhere = ruled("one() ==>> uno()", false, cx).await?;
    let in_main = "main.rs [\"9:19-30 part::uno()\", \"9:19-30 part::uno()\"]";
    let in_part = "part.rs [\"12:19-31 crate::part::uno()\"]";
    if everywhere != format!("edit: {in_main}, {in_part}") {
        return Err(format!("the rule came to: {everywhere}"));
    }
    println!("ok  ssr: {everywhere}");

    // 8. And only in what was last selected: the line of the test, where
    //    the names of the rule are those of the module of tests.
    go_to(&part, cx, "assert_eq", 0);
    part.update(cx, |editor, cx| {
        editor.press(Key::Char('V'), cx);
        editor.press(Key::Esc, cx);
    });
    let selected = ruled("super::one() ==>> super::uno()", true, cx).await?;
    if selected != format!("edit: {in_part}") {
        return Err(format!("the rule in the selection came to: {selected}"));
    }
    println!("ok  ssr in the selection: {selected}");

    // 9. What is no rule is said to be none, as rust-analyzer words it.
    let refused = ruled("one()", false, cx).await?;
    if !refused.starts_with("said: ") || refused.contains("Nothing matches") {
        return Err(format!("what is no rule came to: {refused}"));
    }
    println!("ok  ssr refused: {refused}");
    Ok(())
}

/// Tell `done` of what `editor` asks the window to do.
fn follow(editor: &Entity<Editor>, done: &Done, cx: &mut gpui::App) {
    let done = done.clone();
    let name = |path: &Path| {
        path.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string()
    };
    cx.subscribe(editor, move |_, event: &EditorEvent, _| {
        let said = match event {
            EditorEvent::OpenLocation { path, position } => format!(
                "opened {} at {}:{}",
                name(path),
                position.line,
                position.character
            ),
            EditorEvent::OpenUrl(url) => format!("browsed {url}"),
            EditorEvent::Show {
                name,
                text,
                language,
            } => format!("{name} as {language:?}: {text}"),
            EditorEvent::Run { command, cwd } => format!("ran {command} in {cwd:?}"),
            EditorEvent::Message(message) => format!("said: {message}"),
            // The edit is the window's to make: here, what it would write
            // in each file.
            EditorEvent::WorkspaceEdit(edit) => {
                let mut files: Vec<String> = med::lsp::edits_by_file(edit.clone())
                    .into_iter()
                    .map(|(path, edits)| {
                        let written: Vec<String> = edits
                            .iter()
                            .map(|e| {
                                let (from, to) = (e.range.start, e.range.end);
                                let (line, start, end) = (from.line, from.character, to.character);
                                format!("{line}:{start}-{end} {}", e.new_text)
                            })
                            .collect();
                        format!("{} {written:?}", name(&path))
                    })
                    .collect();
                files.sort();
                format!("edit: {}", files.join(", "))
            }
            _ => return,
        };
        done.borrow_mut().push(said);
    })
    .detach();
}

fn main() {
    if !runs("rust-analyzer") || !runs("cargo") {
        println!("skipped: no rust-analyzer, or no cargo, that runs");
        return;
    }
    let dir = std::env::temp_dir().join(format!("med-lsp-rust-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    let dir = dir.canonicalize().unwrap();
    std::fs::write(dir.join("Cargo.toml"), MANIFEST).unwrap();
    std::fs::write(dir.join("src/main.rs"), MAIN).unwrap();
    std::fs::write(dir.join("src/part.rs"), PART).unwrap();

    let cleanup = dir.clone();
    gpui::platform::headless().run(move |cx| {
        med::init_globals(cx);
        // med binds no key: the scenario types the example ones.
        for program in [
            include_str!("../../../examples/vim.mlisp"),
            include_str!("../../../examples/keys.mlisp"),
        ] {
            med::script::eval(program, cx).unwrap();
        }
        let store = cx.new(|_| LspStore::new(dir.clone(), true));
        let done = Done::default();
        let open = |name: &str, text: &str, cx: &mut gpui::App| {
            let path = dir.join("src").join(name);
            let editor = cx.new(|cx| Editor::new(Some(path), text, Some(store.clone()), cx));
            follow(&editor, &done, cx);
            editor
        };
        let main = open("main.rs", MAIN, cx);
        let part = open("part.rs", PART, cx);

        cx.spawn(async move |cx| {
            let result = scenario(main, part, done, store, dir, cx).await;
            let _ = std::fs::remove_dir_all(&cleanup);
            match result {
                Ok(()) => {
                    println!("lsp rust integration: all checks passed");
                    std::process::exit(0);
                }
                Err(error) => {
                    eprintln!("lsp rust integration FAILED: {error}");
                    std::process::exit(1);
                }
            }
        })
        .detach();
    });
}
