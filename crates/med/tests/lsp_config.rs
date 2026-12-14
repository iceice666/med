//! Language servers as the init file sets them up, against `fake_lsp.py`:
//! a language med knows only by name, two servers for it, what each is
//! told (init options, its configuration, the settings sent to it), their
//! diagnostics together, a code action run by the server it came from, a
//! completion whose server is asked what else goes with it, what they say
//! and write to stderr, and the files they asked to be told of.
//!
//! Its own binary with `harness = false`, as `tests/lsp.rs` is: the servers
//! talk from other threads.

use gpui::{AppContext as _, AsyncApp, Entity};
use med::commands::{Commands, Handler};
use med::editor::Editor;
use med::lsp::{LspEvent, LspStore};
use med_vim::Key;
use serde_json::{Value, json};
use std::time::Duration;

fn has_program(name: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(name).is_file()))
}

/// Whether the test can run: `name` is on PATH. Without it the test is
/// skipped, unless MED_TEST_REQUIRE_TOOLS is set (as on CI), where a
/// missing program is a failure rather than a test that ran nothing.
fn require_program(name: &str) -> bool {
    if has_program(name) {
        return true;
    }
    if std::env::var_os("MED_TEST_REQUIRE_TOOLS").is_some_and(|v| !v.is_empty()) {
        panic!("{name} not found in PATH, and MED_TEST_REQUIRE_TOOLS is set");
    }
    println!("skipped: {name} not found in PATH");
    false
}

/// What each server says it was told, by its name.
fn told(editor: &Editor) -> Vec<Value> {
    let mut all: Vec<Value> = editor
        .diagnostics()
        .iter()
        .filter_map(|d| serde_json::from_str(&d.message).ok())
        .collect();
    all.sort_by_key(|v| v["name"].as_str().unwrap_or_default().to_string());
    all
}

/// Poll `check` for up to ten seconds.
async fn wait_for(
    what: &str,
    editor: &Entity<Editor>,
    cx: &mut AsyncApp,
    check: impl Fn(&Editor) -> bool,
) -> Result<(), String> {
    for _ in 0..200 {
        if editor.read_with(cx, |editor, _| check(editor)) {
            return Ok(());
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    let seen = editor.read_with(cx, |e, _| told(e));
    Err(format!(
        "timed out waiting for {what}; the servers say {seen:?}"
    ))
}

/// What the servers asked to have shown, as it came.
type Shown = std::rc::Rc<std::cell::RefCell<Vec<String>>>;

async fn scenario(
    editor: Entity<Editor>,
    store: Entity<LspStore>,
    shown: Shown,
    dir: std::path::PathBuf,
    cx: &mut AsyncApp,
) -> Result<(), String> {
    // 1. Each server is told what it was set up with.
    wait_for("both servers to be told everything", &editor, cx, |e| {
        let told = told(e);
        told.len() == 2
            && told.iter().all(|t| !t["asked"].is_null())
            && !told[0]["pushed"].is_null()
    })
    .await?;
    let seen = editor.read_with(cx, |e, _| told(e));
    let a = json!({ "fake": { "sub": { "level": 3 } }, "other": true });
    let expected_a = json!({
        "name": "fake-a",
        "init": { "mode": "fast" },
        "asked": [{ "level": 3 }, a],
        "pushed": a,
        "ran": [],
        "watched": [],
    });
    if seen[0] != expected_a {
        return Err(format!("fake-a was told {}, not {expected_a}", seen[0]));
    }
    // fake-b has no settings: it is answered null, sent nothing, and has
    // no init options.
    let expected_b = json!({
        "name": "fake-b", "init": null, "asked": [null, null], "pushed": null, "ran": [],
        "watched": [],
    });
    if seen[1] != expected_b {
        return Err(format!("fake-b was told {}, not {expected_b}", seen[1]));
    }
    println!("ok  settings, configuration and init options");

    // 2. Both servers' code actions are offered, and the one chosen is run
    //    by the server that offered it.
    editor.update(cx, |editor, cx| {
        let Some(Handler::Editor(run)) = cx.global::<Commands>().handler("editor.code_action")
        else {
            panic!("editor.code_action is not a command of the editor's");
        };
        run(editor, &Default::default(), cx);
    });
    wait_for("code actions", &editor, cx, |e| {
        e.code_action_titles().len() == 2
    })
    .await?;
    let titles = editor.read_with(cx, |e, _| e.code_action_titles());
    let Some(b) = titles.iter().position(|t| t == "from fake-b") else {
        return Err(format!("fake-b's action is not among {titles:?}"));
    };
    editor.update(cx, |editor, cx| {
        for _ in 0..b {
            editor.press(Key::Char('j'), cx);
        }
        editor.press(Key::Enter, cx);
    });
    wait_for("fake-b to run its command", &editor, cx, |e| {
        let told = told(e);
        told.len() == 2 && told[1]["ran"] == json!([["fake-b"]]) && told[0]["ran"] == json!([])
    })
    .await?;
    println!("ok  code actions of both, run by the one that offered it");

    // 3. Both servers' completions are offered. The one put in is
    //    fake-b's, so fake-b is asked what else goes with it: a line above
    //    that imports it, which the cursor moves down with.
    editor.update(cx, |editor, cx| {
        editor.press(Key::Char('o'), cx);
        editor.type_text("fa", cx);
    });
    wait_for("the completions of both", &editor, cx, |e| {
        e.completion_labels() == ["fake_a", "fake_b"]
    })
    .await?;
    editor.update(cx, |editor, cx| {
        editor.press(Key::Ctrl('n'), cx);
        editor.press(Key::Tab, cx);
    });
    let expected = "use fake_b;\none\nfake_b\n";
    if wait_for("what goes with the completion", &editor, cx, |e| {
        e.buf.text() == expected
    })
    .await
    .is_err()
    {
        let text = editor.read_with(cx, |e, _| e.buf.text());
        return Err(format!("the completion left {text:?}, not {expected:?}"));
    }
    let cursor = editor.read_with(cx, |e, _| e.vim.cursor);
    if cursor != expected.len() - 1 {
        return Err(format!("the cursor is at {cursor} after the import"));
    }
    println!("ok  a completion, and what its server said goes with it");

    // 4. What a server asks to have shown is shown, its first line; that,
    //    what it logs and what it writes to stderr are kept.
    let mut said = shown.borrow().clone();
    said.sort();
    if said != ["fake-a: hello from fake-a", "fake-b: hello from fake-b"] {
        return Err(format!("the servers had {said:?} shown"));
    }
    let log = store.read_with(cx, |store, _| store.log_text());
    for line in [
        "fake-a [warning] hello from fake-a",
        "fake-a [warning] and more",
        "fake-a [log] fake-a logs",
        "fake-b [stderr] fake-b is up",
    ] {
        if !log.lines().any(|l| l == line) {
            return Err(format!("{line:?} is not in the log:\n{log}"));
        }
    }
    println!("ok  messages shown, and kept with what was written to stderr");

    // 5. Each server is told of the files it asked about: the `.seen`
    //    ones that are made (1) or deleted (3), not the others.
    std::fs::write(dir.join("other.txt"), "x").map_err(|e| e.to_string())?;
    std::fs::write(dir.join("new.seen"), "x").map_err(|e| e.to_string())?;
    wait_for("the servers to hear of new.seen", &editor, cx, |e| {
        let told = told(e);
        told.len() == 2
            && told
                .iter()
                .all(|t| t["watched"] == json!([["new.seen", 1]]))
    })
    .await?;
    std::fs::write(dir.join("new.seen"), "xy").map_err(|e| e.to_string())?;
    std::fs::remove_file(dir.join("new.seen")).map_err(|e| e.to_string())?;
    // Written and then deleted is deleted, said once or, on a system
    // that says each thing as it happens, more than once; never changed.
    wait_for("the servers to hear new.seen is gone", &editor, cx, |e| {
        let told = told(e);
        told.len() == 2
            && told.iter().all(|t| {
                let watched = t["watched"].as_array().map_or(&[][..], Vec::as_slice);
                watched.len() >= 2
                    && watched[0] == json!(["new.seen", 1])
                    && watched[1..].iter().all(|w| *w == json!(["new.seen", 3]))
            })
    })
    .await?;
    println!("ok  told of the files asked about, as they are made and deleted");
    Ok(())
}

fn main() {
    if !require_program("python3") {
        return;
    }
    let server = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake_lsp.py");
    let dir = std::env::temp_dir().join(format!("med-lsp-config-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    let file = dir.join("main.fake");
    let source = "one\n";
    std::fs::write(&file, source).unwrap();

    let cleanup = dir.clone();
    gpui::platform::headless().run(move |cx| {
        med::init_globals(cx);
        let script = server.display().to_string();
        let program = format!(
            r#"
            (deflanguage "fake" :extensions '("fake"))
            (lsp-server "fake-a" :command "python3" :args '({script:?} "fake-a")
              :languages '("fake")
              :init-options '(:mode "fast")
              :settings '(:fake (:sub (:level 3)) :other true))
            (lsp-server "fake-b" :command "python3" :args '({script:?} "fake-b")
              :languages '("fake"))
            "#
        );
        med::script::eval(&program, cx).unwrap();
        for program in [
            include_str!("../../../examples/vim.mlisp"),
            include_str!("../../../examples/keys.mlisp"),
        ] {
            med::script::eval(program, cx).unwrap();
        }
        let store = cx.new(|_| LspStore::new(dir.clone(), true));
        let shown = Shown::default();
        cx.subscribe(&store, {
            let shown = shown.clone();
            move |_, event: &LspEvent, _| {
                if let LspEvent::Message(message) = event {
                    shown.borrow_mut().push(message.clone());
                }
            }
        })
        .detach();
        let editor = cx.new(|cx| Editor::new(Some(file.clone()), source, Some(store.clone()), cx));

        cx.spawn(async move |cx| {
            let result = scenario(editor, store, shown, dir, cx).await;
            let _ = std::fs::remove_dir_all(&cleanup);
            match result {
                Ok(()) => {
                    println!("lsp config integration: all checks passed");
                    std::process::exit(0);
                }
                Err(error) => {
                    eprintln!("lsp config integration FAILED: {error}");
                    std::process::exit(1);
                }
            }
        })
        .detach();
    });
}
