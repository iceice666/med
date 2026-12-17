//! Language servers as the init file sets them up, against `fake_lsp.py`:
//! a language med knows only by name, two servers for it, what each is
//! told (init options, its configuration, the settings sent to it), their
//! diagnostics together, a code action run by the server it came from, a
//! completion whose server is asked what else goes with it, what they say
//! and write to stderr, what they ask and are answered, the files they
//! asked to be told of, all that a diagnostic says, code actions that come
//! without their edit (the fix a server prefers, and the ones made when
//! the file is written), and the diagnostics a server gives when asked.
//! Then what else a server can be asked: to format a part of a file, what
//! is around a place, the types a type is made from, where the text
//! leads, the colors written in it, what can be folded, the parts that
//! are to be the same, to set right what was typed, and the tokens of a
//! part of a file. And last what one server alone is asked, of the one
//! that says it is rust-analyzer and the one that says it is clangd.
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
        "renamed": [],
    });
    if seen[0] != expected_a {
        return Err(format!("fake-a was told {}, not {expected_a}", seen[0]));
    }
    // fake-b has no settings: it is answered null, sent nothing, and has
    // no init options.
    let expected_b = json!({
        "name": "fake-b", "init": null, "asked": [null, null], "pushed": null, "ran": [],
        "watched": [], "answered": "nothing yet", "renamed": [],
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
    // The one chosen in the list is asked about: what its server says
    // of it at length is shown with it.
    wait_for("what fake-a says of its completion", &editor, cx, |e| {
        e.completion_doc_text().as_deref() == Some("all about fake-a")
    })
    .await?;
    editor.update(cx, |editor, cx| editor.press(Key::Ctrl('n'), cx));
    wait_for("what fake-b says of its completion", &editor, cx, |e| {
        e.completion_doc_text().as_deref() == Some("all about fake-b")
    })
    .await?;
    editor.update(cx, |editor, cx| editor.press(Key::Tab, cx));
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
    // Once in, the command that came with it is run, by its server.
    wait_for("the command of the completion", &editor, cx, |e| {
        let told = told(e);
        told.len() == 2
            && told[0]["ran"] == json!([])
            && told[1]["ran"] == json!([["fake-b"], ["after fake_b"]])
    })
    .await?;
    println!("ok  a completion, what its server says of it, and what goes with it");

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
        editor.save(false, cx).map_err(|e| format!("{e:#}"))?;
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
        editor.save(false, cx).map_err(|e| format!("{e:#}"))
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

    // 10. Renaming with no name given starts from the name the server
    //     says is there, on the command line.
    editor.update(cx, |editor, cx| editor.press(Key::Esc, cx));
    run_command(&editor, "editor.rename", cx);
    let line = |editor: &Editor| {
        editor
            .vim
            .cmdline()
            .map(|(kind, text)| (kind, text.to_string()))
    };
    wait_for("the name to start from", &editor, cx, |e| {
        line(e) == Some((':', "rename name-of-fake-a".to_string()))
    })
    .await
    .map_err(|e| {
        format!(
            "{e}; the line was {:?}",
            editor.read_with(cx, |e, _| line(e))
        )
    })?;
    editor.update(cx, |editor, cx| editor.press(Key::Esc, cx));
    println!("ok  a rename started from the name the server gave");

    // 11. Asked for the signature of a call, a server is told why: a
    //     character it named was typed, the text changed, or it was asked
    //     for by hand; and what it said last, while that is shown.
    let signature = |editor: &Editor| editor.signature_text().map(|(label, _)| label.to_string());
    // What is typed, or nothing for the command, and what is said then.
    let steps = [
        ("(", "sig1 kind=2 char=( again=False after=None"),
        (",", "sig2 kind=2 char=, again=True after=sig1"),
        ("q", "sig3 kind=3 char=None again=True after=sig2"),
        ("", "sig4 kind=1 char=None again=True after=sig3"),
    ];
    editor.update(cx, |editor, cx| editor.press(Key::Char('A'), cx));
    for (typed, said) in steps {
        match typed {
            "" => run_command(&editor, "editor.signature_help", cx),
            typed => editor.update(cx, |editor, cx| editor.type_text(typed, cx)),
        }
        let shown = wait_for("the signature", &editor, cx, |e| {
            signature(e).as_deref() == Some(said)
        });
        if let Err(problem) = shown.await {
            let label = editor.read_with(cx, |e, _| signature(e));
            return Err(format!(
                "{problem}; after {typed:?} the signature was {label:?}"
            ));
        }
    }
    editor.update(cx, |editor, cx| editor.press(Key::Esc, cx));
    println!("ok  a signature asked for with why, and with what was said last");

    // 12. A hint comes with only what it shows. Its server is asked for
    //     the rest when it is wanted: the place it names, and the edit
    //     that writes it into the text.
    editor.update(cx, |editor, cx| {
        editor.options.inlay_hints = Some(true);
        editor.press(Key::Char('g'), cx);
        editor.press(Key::Char('g'), cx);
        editor.request_hints(cx);
    });
    wait_for("the hint", &editor, cx, |e| e.inlay_hint_texts() == [": T"]).await?;
    run_command(&editor, "editor.inlay_hint_goto", cx);
    let named = "places the hint names: \": T\" at line 1";
    for _ in 0..200 {
        if shown.borrow().iter().any(|line| line == named) {
            break;
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    if !shown.borrow().iter().any(|line| line == named) {
        return Err(format!("the hint named no place: {:?}", shown.borrow()));
    }
    let before = editor.read_with(cx, |e, _| e.buf.line_string(0));
    run_command(&editor, "editor.inlay_hint_insert", cx);
    let written = format!("{}: T{}", &before[..3], &before[3..]);
    wait_for("the hint to be written", &editor, cx, |e| {
        e.buf.line_string(0) == written
    })
    .await
    .map_err(|e| {
        let line = editor.read_with(cx, |e, _| e.buf.line_string(0));
        format!("{e}; the line was {line:?}, not {written:?}")
    })?;
    println!("ok  a hint asked for whole: the place it names, and what it writes");

    // 13. The lenses of a line are shown after it, those of both servers
    //     together, each asked for whole if it came without its title.
    //     They are asked for again when a server says they changed.
    editor.update(cx, |editor, _| editor.options.code_lens = Some(true));
    let lenses = |n: u32| {
        let of = |name: &str| format!("run {name} #{n} | more of {name}");
        vec![(0, format!("{} | {}", of("fake-a"), of("fake-b")))]
    };
    for asked in [1, 2] {
        let mut shown = Vec::new();
        for _ in 0..200 {
            shown = editor.update(cx, |editor, cx| {
                editor.request_lenses(cx);
                editor.lens_texts()
            });
            if shown == lenses(asked) {
                break;
            }
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        }
        if shown != lenses(asked) {
            return Err(format!("asked {asked} times, the lenses were {shown:?}"));
        }
    }
    println!("ok  lenses shown after their line, and asked for again when told to");

    // 14. The servers that asked are told of a file to be moved, and say
    //     what else is to change: here, a file to make and write to.
    //     They are told when it was moved. A file they did not ask about
    //     is nothing to them.
    let (old, new) = (dir.join("it.moved"), dir.join("there.moved"));
    let none = store.read_with(cx, |store, _| {
        store
            .will_rename_files(&dir.join("other.txt"), &dir.join("b.txt"))
            .is_none()
    });
    let asked = store.read_with(cx, |store, _| store.will_rename_files(&old, &new));
    let (true, Some(asked)) = (none, asked) else {
        return Err("the servers were not asked of the right files to be moved".into());
    };
    let edits = asked.await;
    let steps: Vec<Vec<med::lsp::EditStep>> = edits.into_iter().map(med::lsp::edit_steps).collect();
    let made = |name: &str| {
        let path = dir.join(format!("by-{name}.txt"));
        let at = lsp_types::Position::new(0, 0);
        let insert = lsp_types::TextEdit {
            range: lsp_types::Range::new(at, at),
            new_text: "it.moved to there.moved\n".into(),
        };
        vec![
            med::lsp::EditStep::Create {
                path: path.clone(),
                overwrite: false,
                keep: true,
            },
            med::lsp::EditStep::Text(path, vec![insert]),
        ]
    };
    if steps != [made("fake-a"), made("fake-b")] {
        return Err(format!(
            "for a file to be moved, the servers said {steps:?}"
        ));
    }
    store.read_with(cx, |store, _| store.did_rename_files(&old, &new, false));
    wait_for("the servers to hear of the file moved", &editor, cx, |e| {
        let told = told(e);
        let moved = json!([["it.moved", "there.moved"]]);
        told.len() == 2 && told.iter().all(|t| t["renamed"] == moved)
    })
    .await?;
    println!("ok  told of a file to be moved, and of the file moved");

    // 15. With lines selected, the server formats them and not the file,
    //     and the selection is left.
    editor.update(cx, |editor, cx| {
        for key in ['g', 'g', 'V'] {
            editor.press(Key::Char(key), cx);
        }
    });
    run_command(&editor, "editor.format", cx);
    wait_for("the lines to be formatted", &editor, cx, |e| {
        e.buf.line_string(0).starts_with("fmt(0:0-1:0)") && e.vim.mode == med_vim::Mode::Normal
    })
    .await
    .map_err(|e| {
        let line = editor.read_with(cx, |e, _| e.buf.line_string(0));
        format!("{e}; the line was {line:?}")
    })?;
    println!("ok  a part of the file formatted");

    // 15a. The lines of a range, as `:2,3format` gives them, and the
    //      lines an operator went over, as `=j` does: those lines and
    //      not the file.
    editor.update(cx, |editor, cx| {
        let Some(Handler::Editor(run)) = cx.global::<Commands>().handler("editor.format") else {
            panic!("editor.format is not a command of the editor's");
        };
        let args = med::commands::Args {
            range: Some((1, 2)),
            ..Default::default()
        };
        run(editor, &args, cx);
    });
    wait_for("the lines of a range to be formatted", &editor, cx, |e| {
        e.buf.line_string(1).starts_with("fmt(1:0-3:0)")
    })
    .await?;
    editor.update(cx, |editor, cx| {
        for key in ['g', 'g', '=', 'j'] {
            editor.press(Key::Char(key), cx);
        }
    });
    wait_for(
        "the lines of an operator to be formatted",
        &editor,
        cx,
        |e| e.buf.line_string(0).starts_with("fmt(0:0-2:0)"),
    )
    .await
    .map_err(|e| {
        let line = editor.read_with(cx, |e, _| e.buf.line_string(0));
        format!("{e}; the line was {line:?}")
    })?;
    println!("ok  the lines of a range and of an operator formatted");

    // 15b. Neither server says it formats a whole file, and one asked to
    //      anyway never answers, as slang-server does not. So none is
    //      asked, and `:w` with format-on-save does not wait for one.
    let path = editor.read_with(cx, |e, _| e.path.clone().unwrap());
    if store.read_with(cx, |store, _| store.formatting(&path, 4, true).is_some()) {
        return Err("a server that does not format a file was asked to".into());
    }
    let started = std::time::Instant::now();
    editor
        .update(cx, |editor, cx| {
            editor.options.format_on_save = Some(true);
            let saved = editor.save(true, cx);
            editor.options.format_on_save = None;
            saved
        })
        .map_err(|error| format!("saved: {error:#}"))?;
    if started.elapsed() >= Duration::from_millis(500) {
        return Err(format!("the save waited {:?}", started.elapsed()));
    }
    println!("ok  no server that does not format is waited for");

    // 15c. Nor one that says it has no code actions, and asked for them
    //      anyway never answers: with code actions made before the file
    //      is written, `:w` does not wait for it.
    let quiet_file = dir.join("main.quiet");
    std::fs::write(&quiet_file, "one\n").map_err(|e| e.to_string())?;
    let quiet = cx.new(|cx| Editor::new(Some(quiet_file), "one\n", Some(store.clone()), cx));
    wait_for("fake-quiet to have the file", &quiet, cx, |e| {
        !e.diagnostics().is_empty()
    })
    .await?;
    let started = std::time::Instant::now();
    quiet
        .update(cx, |editor, cx| {
            editor.options.code_actions_on_save = Some(vec!["source.organizeImports".into()]);
            editor.save(false, cx)
        })
        .map_err(|error| format!("saved: {error:#}"))?;
    if started.elapsed() >= Duration::from_millis(500) {
        return Err(format!("the save waited {:?}", started.elapsed()));
    }
    println!("ok  no server without code actions is waited for");

    // 16. What is around the cursor is selected part by part, as the
    //     server sees it, and gone back through. It is asked once.
    editor.update(cx, |editor, cx| {
        for key in ['g', 'g', 'l'] {
            editor.press(Key::Char(key), cx);
        }
    });
    let steps = [
        ("editor.select_larger", Some((1, 2))),
        ("editor.select_larger", Some((0, 3))),
        ("editor.select_larger", Some((0, 5))),
        ("editor.select_larger", Some((0, 5))),
        ("editor.select_smaller", Some((0, 3))),
        ("editor.select_smaller", Some((1, 2))),
        ("editor.select_smaller", None),
        ("editor.select_smaller", None),
    ];
    for (at, (command, selected)) in steps.into_iter().enumerate() {
        run_command(&editor, command, cx);
        let done = wait_for("the selection", &editor, cx, |e| e.selected() == selected);
        if let Err(problem) = done.await {
            let now = editor.read_with(cx, |e, _| e.selected());
            return Err(format!(
                "{problem}; after step {at}, {command}, {now:?} was selected"
            ));
        }
    }
    let cursor = editor.read_with(cx, |e, _| e.vim.cursor);
    if cursor != 1 {
        return Err(format!("the selection gone, the cursor was at {cursor}"));
    }
    println!("ok  the selection grown through what is around the cursor, and back");

    // 17. What a type is made from, and what is made from it. The server
    //     is told of the type as it said it, more than lsp-types reads.
    for (command, listed) in [
        (
            "editor.supertypes",
            "supertypes: \"interface Super-of-fake-a\" at line 1",
        ),
        (
            "editor.subtypes",
            "subtypes: \"class Sub-of-fake-a\" at line 0",
        ),
    ] {
        run_command(&editor, command, cx);
        for _ in 0..200 {
            if shown.borrow().iter().any(|line| line == listed) {
                break;
            }
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        }
        if !shown.borrow().iter().any(|line| line == listed) {
            return Err(format!("{command} listed {:?}", shown.borrow()));
        }
    }
    println!("ok  the types a type is made from, and those made from it");

    // 18. The text under the cursor leads somewhere, which its server
    //     says when asked for the whole link: a line of this file.
    run_command(&editor, "editor.open_link", cx);
    let led = "opened main.fake at 1:0";
    for _ in 0..200 {
        if shown.borrow().iter().any(|line| line == led) {
            break;
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    if !shown.borrow().iter().any(|line| line == led) {
        return Err(format!("the link led nowhere: {:?}", shown.borrow()));
    }
    println!("ok  a link followed to where its server says it leads");

    // 19. The colors a server finds written in the text.
    let orange = vec![("fmt".to_string(), [255, 128, 0, 255])];
    let mut colors = Vec::new();
    for _ in 0..200 {
        colors = editor.update(cx, |editor, cx| {
            editor.request_colors(cx);
            editor.color_texts()
        });
        if colors == orange {
            break;
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    if colors != orange {
        return Err(format!("the colors found were {colors:?}"));
    }
    println!("ok  the colors written in the text");

    // 20. A file with no syntax tree folds where its server says, not
    //     where its indents would have it: here they would nowhere.
    let mut folds = Vec::new();
    for _ in 0..200 {
        folds = editor.update(cx, |editor, cx| {
            editor.request_folds(cx);
            editor.foldable()
        });
        if folds == [(0, 1)] {
            break;
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    if folds != [(0, 1)] {
        return Err(format!("what can be folded was {folds:?}"));
    }
    println!("ok  what can be folded, as the server says");

    // 21. While typing in a part of the text that is to be the same as
    //     another, the other follows; no more once what is typed is not
    //     what the server says such a part holds.
    let second = editor.update(cx, |editor, cx| {
        editor.options.linked_editing = Some(true);
        for key in ['g', 'g', 'i'] {
            editor.press(Key::Char(key), cx);
        }
        editor.buf.line_string(1)
    });
    let other: String = second.chars().take(3).collect();
    let rest: String = second.chars().skip(3).collect();
    let both = Some(vec!["fmt".to_string(), other.clone()]);
    let mut linked = None;
    for _ in 0..200 {
        linked = editor.update(cx, |editor, cx| {
            editor.request_linked(cx);
            editor.linked_texts()
        });
        if linked == both {
            break;
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    if linked != both {
        return Err(format!("the parts to be the same were {linked:?}"));
    }
    let lines = |editor: &Entity<Editor>, cx: &mut AsyncApp| {
        editor.read_with(cx, |e, _| (e.buf.line_string(0), e.buf.line_string(1)))
    };
    editor.update(cx, |editor, cx| editor.type_text("Z", cx));
    let (first, second) = lines(&editor, cx);
    if !first.starts_with("Zfmt(") || second != format!("Zfmt{rest}") {
        return Err(format!(
            "typed in one part, the lines were {first:?} and {second:?}"
        ));
    }
    editor.update(cx, |editor, cx| editor.type_text(" ", cx));
    let (first, second) = lines(&editor, cx);
    let still = editor.read_with(cx, |e, _| e.linked_texts());
    if !first.starts_with("Z fmt(") || second != format!("Zfmt{rest}") || still.is_some() {
        return Err(format!(
            "a space typed in one part, the lines were {first:?} and {second:?}, and {still:?} linked"
        ));
    }
    editor.update(cx, |editor, cx| editor.press(Key::Esc, cx));
    println!("ok  a part of the text followed the one typed in");

    // 22. After a character its server named is typed, the server sets
    //     the text right: here it writes at the start of the line.
    editor.update(cx, |editor, cx| {
        editor.options.format_on_type = Some(true);
        editor.press(Key::Char('A'), cx);
        editor.type_text(";", cx);
    });
    wait_for("the text typed to be set right", &editor, cx, |e| {
        e.buf.line_string(0).starts_with("<;>Z fmt(")
    })
    .await
    .map_err(|e| format!("{e}; the lines were {:?}", lines(&editor, cx)))?;
    editor.update(cx, |editor, cx| editor.press(Key::Enter, cx));
    wait_for("the new line to be set right", &editor, cx, |e| {
        e.buf.line_string(1).starts_with("<nl>")
    })
    .await
    .map_err(|e| format!("{e}; the lines were {:?}", lines(&editor, cx)))?;
    editor.update(cx, |editor, cx| editor.press(Key::Esc, cx));
    println!("ok  what was typed set right by its server");

    // 23. A server that tells only the tokens of a part of a file is
    //     asked for those of a part: of a file this short, all of it.
    let keyword = editor.read_with(cx, |e, _| {
        let start: String = e.buf.line_string(0).chars().take(3).collect();
        vec![(start, "keyword")]
    });
    let mut tokens = Vec::new();
    for _ in 0..200 {
        tokens = editor.update(cx, |editor, cx| {
            editor.request_tokens(cx);
            editor.semantic_token_texts()
        });
        if tokens == keyword {
            break;
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    if tokens != keyword {
        return Err(format!("the tokens of the part were {tokens:?}"));
    }
    println!("ok  the tokens of a part of the file");

    // 24. What is asked of one server alone goes to the one that says it
    //     is that server: fake-a says it is rust-analyzer, and fake-b
    //     that it is clangd.
    editor.update(cx, |editor, cx| {
        editor.press(Key::Char('g'), cx);
        editor.press(Key::Char('g'), cx);
    });
    for (command, done) in [
        (
            "editor.expand_macro",
            "macro expansion as Some(\"rust\"): \
             // What the macro m-of-fake-a comes to.\n\nfn made_by_fake_a() {}\n",
        ),
        (
            "editor.open_docs",
            "browsed https://example.com/docs/fake-a/0",
        ),
        ("editor.parent_module", "opened main.fake at 1:0"),
        ("editor.open_cargo_toml", "opened Cargo.toml at 0:0"),
        ("editor.switch_source_header", "went to main.header"),
    ] {
        shown.borrow_mut().clear();
        run_command(&editor, command, cx);
        for _ in 0..200 {
            if shown.borrow().iter().any(|line| line == done) {
                break;
            }
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        }
        if !shown.borrow().iter().any(|line| line == done) {
            return Err(format!("{command} came to {:?}", shown.borrow()));
        }
    }
    println!("ok  what rust-analyzer alone is asked, and clangd");

    // 25. What can be run at the cursor is listed, and the one chosen is
    //     a command for a terminal, each word as a shell reads it.
    shown.borrow_mut().clear();
    run_command(&editor, "editor.runnables", cx);
    let offered = vec!["test by fake-a".to_string()];
    wait_for("what can be run to be listed", &editor, cx, |e| {
        e.code_action_titles() == offered
    })
    .await?;
    editor.update(cx, |editor, cx| editor.press(Key::Enter, cx));
    let run = "ran cargo test --package p -- 'two words' --exact in Some(\"/somewhere\")";
    if !shown.borrow().iter().any(|line| line == run) {
        return Err(format!("what was run: {:?}", shown.borrow()));
    }
    println!("ok  what can be run at the cursor, run");

    // 26. rust-analyzer reads the project again when told to, and what
    //     it then says is wrong with it stays in the status line, its
    //     first line, until it says it is well.
    let status = |cx: &mut AsyncApp| {
        let path = editor.read_with(cx, |e, _| e.path.clone());
        store.read_with(cx, |store, _| store.status(&path?))
    };
    for (command, ran, said) in [
        (
            "editor.reload_project",
            "reloaded",
            "fake-a: fake-a is not well, fake-b",
        ),
        ("editor.rebuild_macros", "rebuilt", "fake-a, fake-b"),
    ] {
        run_command(&editor, command, cx);
        wait_for("rust-analyzer to do as told", &editor, cx, |e| {
            let ran_by = |server: usize| told(e)[server]["ran"].to_string();
            ran_by(0).contains(ran) && !ran_by(1).contains(ran)
        })
        .await?;
        let mut status_now = None;
        for _ in 0..200 {
            status_now = status(cx);
            if status_now.as_deref() == Some(said) {
                break;
            }
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        }
        if status_now.as_deref() != Some(said) {
            return Err(format!("after {command} the status was {status_now:?}"));
        }
    }
    let log = store.read_with(cx, |store, _| store.log_text());
    if !log.contains("fake-a is not well") || !log.contains("and more") {
        return Err(format!("what was wrong is not in the log: {log:?}"));
    }
    println!("ok  rust-analyzer told to read the project again, and how it is");

    // 27. Code of one shape made into code of another, by a rule of
    //     rust-analyzer's. With no rule, the `:` line is opened for one:
    //     for what is selected, when something is.
    let ssr = |rule: &str, selected: bool, cx: &mut AsyncApp| {
        editor.update(cx, |editor, cx| {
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
    let asked_with = |cx: &mut AsyncApp| {
        editor.update(cx, |editor, cx| {
            let line = editor.vim.cmdline().map(|(_, text)| text.to_string());
            editor.press(Key::Esc, cx);
            line
        })
    };
    ssr("", false, cx);
    let everywhere = asked_with(cx);
    editor.update(cx, |editor, cx| {
        for key in "ggjV".chars() {
            editor.press(Key::Char(key), cx);
        }
    });
    ssr("", false, cx);
    let in_selection = asked_with(cx);
    if (everywhere.as_deref(), in_selection.as_deref()) != (Some("ssr "), Some("ssr! ")) {
        return Err(format!(
            "the rule was asked for with {everywhere:?} and {in_selection:?}"
        ));
    }
    // Everywhere, and then in the line last selected, the second.
    for (selected, line, written) in [(false, 0, "ssr(a ==>> b|0)"), (true, 1, "ssr(a ==>> b|1)")] {
        ssr("a ==>> b", selected, cx);
        wait_for("the rule to be done", &editor, cx, |e| {
            e.buf.line_string(line).starts_with(written)
        })
        .await?;
    }
    // A rule that is none, and one that nothing matches, are said.
    for (rule, said) in [
        ("no rule", "Cannot find delimiter"),
        ("nothing ==>> x", "said: Nothing matches nothing ==>> x"),
    ] {
        shown.borrow_mut().clear();
        ssr(rule, false, cx);
        for _ in 0..200 {
            if shown.borrow().iter().any(|line| line.contains(said)) {
                break;
            }
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        }
        if !shown.borrow().iter().any(|line| line.contains(said)) {
            return Err(format!("the rule {rule:?} came to {:?}", shown.borrow()));
        }
    }
    println!("ok  code of one shape made into another, by a rule");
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
            (deflanguage "quiet" :extensions '("quiet"))
            (lsp-server "fake-quiet" :command "python3" :args '({script:?} "fake-quiet")
              :languages '("quiet"))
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
        let places = shown.clone();
        cx.subscribe(
            &editor,
            move |editor, event: &EditorEvent, cx| match event {
                EditorEvent::WorkspaceEdit(edit) => {
                    for (_, edits) in med::lsp::edits_by_file(edit.clone()) {
                        editor.update(cx, |editor, cx| editor.apply_text_edits(&edits, cx));
                    }
                }
                // The places to go to are the window's to list.
                EditorEvent::Locations {
                    what, places: to, ..
                } => {
                    let lines = to.iter().map(|place| {
                        let line = place.location.range.start.line;
                        format!(
                            "{:?} at line {line}",
                            place.label.as_deref().unwrap_or_default()
                        )
                    });
                    let lines: Vec<String> = lines.collect();
                    places
                        .borrow_mut()
                        .push(format!("{what}: {}", lines.join(", ")));
                }
                // And so is the file to go to.
                EditorEvent::OpenLocation { path, position } => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let (line, column) = (position.line, position.character);
                    places
                        .borrow_mut()
                        .push(format!("opened {name} at {line}:{column}"));
                }
                // A page is the window's to have opened, which here none is.
                EditorEvent::OpenUrl(url) => places.borrow_mut().push(format!("browsed {url}")),
                EditorEvent::OpenFile(path) => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    places.borrow_mut().push(format!("went to {name}"));
                }
                // The text to show is the window's to put in a tab.
                EditorEvent::Show {
                    name,
                    text,
                    language,
                } => places
                    .borrow_mut()
                    .push(format!("{name} as {language:?}: {text}")),
                // And the program to run is its to give a terminal.
                EditorEvent::Run { command, cwd } => places
                    .borrow_mut()
                    .push(format!("ran {command} in {cwd:?}")),
                EditorEvent::Message(message) => {
                    places.borrow_mut().push(format!("said: {message}"))
                }
                _ => {}
            },
        )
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
