//! Language servers as the init file sets them up, against `fake_lsp.py`:
//! a language med knows only by name, two servers for it, what each is
//! told (init options, its configuration, the settings sent to it), their
//! diagnostics together, a code action run by the server it came from, a
//! completion whose server is asked what else goes with it, what they say
//! and write to stderr, what they ask and are answered, the files they
//! asked to be told of, all that a diagnostic says, code actions that come
//! without their edit (the fix a server prefers, and the ones made when
//! the file is written), and the diagnostics a server gives when asked.
//!
//! Its own binary with `harness = false`, as `tests/lsp.rs` is: the servers
//! talk from other threads.

use gpui::{AppContext as _, AsyncApp, Entity};
use med::commands::{Commands, Handler};
use med::editor::{Editor, EditorEvent};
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

/// What `server` said of the file when asked, as `fake_lsp.py` words it:
/// which time it was asked, what it was told it answered before, and what
/// it calls this answer.
fn pulled(editor: &Editor, server: &str) -> Option<(u64, String, String)> {
    let start = format!("pulled by {server} ({server}-id): pull ");
    let mut said = editor.diagnostics().iter();
    let rest = said.find_map(|d| d.message.strip_prefix(&start))?;
    let (pull, rest) = rest.split_once(" after ")?;
    let (previous, id) = rest.split_once(" as ")?;
    Some((pull.parse().ok()?, previous.to_string(), id.to_string()))
}

/// Run one of the editor's commands.
fn run_command(editor: &Entity<Editor>, name: &str, cx: &mut AsyncApp) {
    editor.update(cx, |editor, cx| {
        let Some(Handler::Editor(run)) = cx.global::<Commands>().handler(name) else {
            panic!("{name} is not a command of the editor's");
        };
        run(editor, &Default::default(), cx);
    });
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
        "answered": "nothing yet",
    });
    if seen[0] != expected_a {
        return Err(format!("fake-a was told {}, not {expected_a}", seen[0]));
    }
    // fake-b has no settings: it is answered null, sent nothing, and has
    // no init options.
    let expected_b = json!({
        "name": "fake-b", "init": null, "asked": [null, null], "pushed": null, "ran": [],
        "watched": [], "answered": "nothing yet",
    });
    if seen[1] != expected_b {
        return Err(format!("fake-b was told {}, not {expected_b}", seen[1]));
    }
    println!("ok  settings, configuration and init options");

    // 1b. A server that gives diagnostics when asked is asked once it is
    //     ready, by what it calls them. It gives up the first time, and
    //     is asked again; it is told of no answer before its first.
    for server in ["fake-a", "fake-b"] {
        let first = Some((2, "None".to_string(), format!("{server}-0")));
        let asked = wait_for("the diagnostics asked for", &editor, cx, |e| {
            pulled(e, server) == first
        });
        if let Err(problem) = asked.await {
            let said = editor.read_with(cx, |e, _| pulled(e, server));
            return Err(format!("{problem}; asked, {server} said {said:?}"));
        }
    }
    println!("ok  diagnostics asked for, and asked for again when told to");

    // 2. Both servers' code actions are offered, and the one chosen is run
    //    by the server that offered it.
    run_command(&editor, "editor.code_action", cx);
    wait_for("code actions", &editor, cx, |e| {
        e.code_action_titles().len() == 4
    })
    .await?;
    let titles = editor.read_with(cx, |e, _| e.code_action_titles());
    // The one a server prefers is first; the rest are as they came.
    if titles
        != [
            "fix by fake-b",
            "from fake-a",
            "fix by fake-a",
            "from fake-b",
        ]
    {
        return Err(format!("the code actions are {titles:?}"));
    }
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

    // 2b. Having run it, fake-b says its diagnostics are to be asked for
    //     again: it is asked, and told what it called its last answer.
    let refreshed = Some((3, "fake-b-0".to_string(), "fake-b-1".to_string()));
    let asked = wait_for("fake-b to be asked again", &editor, cx, |e| {
        pulled(e, "fake-b") == refreshed
    });
    if let Err(problem) = asked.await {
        let said = editor.read_with(cx, |e, _| pulled(e, "fake-b"));
        return Err(format!("{problem}; asked again, fake-b said {said:?}"));
    }
    println!("ok  diagnostics asked for again when the server says to");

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
    said.retain(|line| !line.contains(" asks: "));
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

    // 4b. What a server asks waits for its answer, one question shown at
    //     a time. The answers are listed under it, with one more that is
    //     none of them; the one chosen goes back as the server sent it.
    for _ in 0..200 {
        if store.read_with(cx, |store, _| store.questions().len()) == 2 {
            break;
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    let asked = store.read_with(cx, |store, _| store.questions().to_vec());
    let [first, second] = &asked[..] else {
        return Err(format!("the servers asked {asked:?}"));
    };
    let question = |name: &str| format!("{name} asks: go on, {name}?\nor not");
    let shown_asked = |shown: &Shown| -> Vec<String> {
        let shown = shown.borrow();
        let asked = shown.iter().filter(|line| line.contains(" asks: "));
        asked.cloned().collect()
    };
    if shown_asked(&shown) != [question(&first.server)] {
        return Err(format!("asked: {:?}", shown_asked(&shown)));
    }
    let titles = editor.update(cx, |editor, cx| {
        editor.offer_answers(store.clone(), first, cx);
        let heading = editor.menu_heading().map(str::to_string);
        (heading, editor.code_action_titles())
    });
    let heading = format!("{0}: go on, {0}?\nor not", first.server);
    if titles
        != (
            Some(heading),
            vec!["yes".into(), "no".into(), "None of these".into()],
        )
    {
        return Err(format!("the answers were listed as {titles:?}"));
    }
    // Closed without an answer, the question still waits.
    editor.update(cx, |editor, cx| editor.press(Key::Esc, cx));
    if store.read_with(cx, |store, _| store.questions().len()) != 2 {
        return Err("a question closed was taken for answered".into());
    }
    editor.update(cx, |editor, cx| {
        editor.offer_answers(store.clone(), first, cx);
        editor.press(Key::Char('1'), cx);
    });
    // The other is shown now, and is answered with none of its answers.
    if shown_asked(&shown) != [question(&first.server), question(&second.server)] {
        return Err(format!("asked: {:?}", shown_asked(&shown)));
    }
    editor.update(cx, |editor, cx| {
        editor.offer_answers(store.clone(), second, cx);
        editor.press(Key::Char('3'), cx);
    });
    let (yes, none) = (first.server.to_string(), second.server.to_string());
    wait_for("the servers to be answered", &editor, cx, |e| {
        let answered = |name: &str| {
            let told = told(e);
            let of = told.iter().find(|t| t["name"] == name);
            of.map(|t| t["answered"].clone())
        };
        answered(&yes) == Some(json!({ "title": "yes", "more": yes }))
            && answered(&none) == Some(Value::Null)
    })
    .await?;
    let left = store.read_with(cx, |store, _| store.questions().len());
    let again = editor.update(cx, |editor, cx| {
        editor.offer_answers(store.clone(), first, cx);
        editor.press(Key::Enter, cx);
        store.update(cx, |store, cx| store.reply(first.id, Some(0), cx))
    });
    if left != 0 || again {
        return Err(format!("{left} questions left; answered twice: {again}"));
    }
    println!("ok  what a server asks, answered from the list of its answers");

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

    // 6. All a diagnostic says is kept: where it is from, where to read
    //    of it, how its text is to be drawn, the other place it is about.
    let old: Vec<_> = editor.read_with(cx, |e, _| {
        let old = e
            .diagnostics()
            .iter()
            .filter(|d| d.message.starts_with("old name"));
        old.cloned().collect()
    });
    let Some(a) = old.iter().find(|d| d.source.as_deref() == Some("fake-a")) else {
        return Err(format!("fake-a's diagnostic is not among {old:?}"));
    };
    let related: Vec<&str> = a.related.iter().map(|r| r.message.as_str()).collect();
    if old.len() != 2
        || a.headline() != "old name  fake-a(7)"
        || a.href.as_deref() != Some("https://example.com/fake-a")
        || !a.unnecessary
        || !a.deprecated
        || related != ["named here by fake-a"]
    {
        return Err(format!("the diagnostics say {old:?}"));
    }
    println!("ok  a diagnostic's source, code, page, tags and other place");

    // 7. The fix a server prefers is made at once: fake-b's, which comes
    //    without its edit, so fake-b is asked for the whole of it.
    let before = editor.read_with(cx, |e, _| e.buf.text());
    run_command(&editor, "editor.quick_fix", cx);
    let expected = format!("fixed by fake-b\n{before}");
    if wait_for("the preferred fix", &editor, cx, |e| {
        e.buf.text() == expected
    })
    .await
    .is_err()
    {
        let text = editor.read_with(cx, |e, _| e.buf.text());
        return Err(format!("the fix left {text:?}, not {expected:?}"));
    }
    println!("ok  the fix a server prefers, asked for whole");

    // 8. Written, the file first has the code actions of the kinds named
    //    made of it: the first server's, and not its fix, which is of
    //    another kind.
    let written = editor.update(cx, |editor, cx| {
        editor.options.code_actions_on_save = Some(vec!["source.organizeImports".into()]);
        editor.save(cx).map_err(|e| format!("{e:#}"))?;
        let path = editor.path.clone().ok_or("the file has no name")?;
        std::fs::read_to_string(path).map_err(|e| e.to_string())
    })?;
    let expected = format!("organized by fake-a\n{expected}");
    if written != expected {
        return Err(format!(
            "the file was written as {written:?}, not {expected:?}"
        ));
    }
    println!("ok  the code actions of a kind, made before the file is written");

    // 9. Asked again with the text as it was, a server says nothing
    //    changed, and what it said stays. After a change it is told what
    //    it called its last answer, and what it says then takes its place.
    wait_for(
        "what fake-a says of the text as written",
        &editor,
        cx,
        |e| pulled(e, "fake-a").is_some_and(|(_, previous, id)| previous != id),
    )
    .await?;
    // What is still on its way is in by now.
    cx.background_executor()
        .timer(Duration::from_millis(800))
        .await;
    let Some((asked, _, id)) = editor.read_with(cx, |e, _| pulled(e, "fake-a")) else {
        return Err("fake-a says nothing when asked".into());
    };
    editor.update(cx, |editor, cx| {
        editor.options.code_actions_on_save = Some(Vec::new());
        editor.save(cx).map_err(|e| format!("{e:#}"))
    })?;
    cx.background_executor()
        .timer(Duration::from_millis(800))
        .await;
    let still = editor.read_with(cx, |e, _| pulled(e, "fake-a"));
    if still.as_ref().map(|(asked, _, id)| (*asked, id.as_str())) != Some((asked, id.as_str())) {
        return Err(format!(
            "with nothing changed, fake-a's {id} became {still:?}"
        ));
    }
    editor.update(cx, |editor, cx| editor.type_text("z", cx));
    let again = wait_for("fake-a to be asked after the change", &editor, cx, |e| {
        // Asked in between as well, when it said nothing changed.
        pulled(e, "fake-a").is_some_and(|(again, previous, _)| again >= asked + 2 && previous == id)
    });
    if let Err(problem) = again.await {
        let said = editor.read_with(cx, |e, _| pulled(e, "fake-a"));
        return Err(format!(
            "{problem}; after {id} at {asked}, fake-a said {said:?}"
        ));
    }
    println!("ok  nothing changed kept what was said, and a change asked again");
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
            move |_, event: &LspEvent, _| match event {
                LspEvent::Message(message) => shown.borrow_mut().push(message.clone()),
                LspEvent::Asked(question) => {
                    let asked = format!("{} asks: {}", question.server, question.message);
                    shown.borrow_mut().push(asked);
                }
                _ => {}
            }
        })
        .detach();
        let editor = cx.new(|cx| Editor::new(Some(file.clone()), source, Some(store.clone()), cx));
        // The edits a code action asks for are the window's to make: here
        // there is none, and the one file is edited.
        cx.subscribe(&editor, |editor, event: &EditorEvent, cx| {
            if let EditorEvent::WorkspaceEdit(edit) = event {
                for (_, edits) in med::lsp::edits_by_file(edit.clone()) {
                    editor.update(cx, |editor, cx| editor.apply_text_edits(&edits, cx));
                }
            }
        })
        .detach();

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
