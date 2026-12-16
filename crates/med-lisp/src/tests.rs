use crate::{Error, ErrorKind, Interp, Span, Symbol, Value, read};

fn eval(source: &str) -> Value {
    match Interp::new().eval_str(source, &mut ()) {
        Ok(value) => value,
        Err(error) => panic!("{source}: {error}"),
    }
}

fn fail(source: &str) -> Error {
    match Interp::new().eval_str(source, &mut ()) {
        Ok(value) => panic!("{source}: expected an error, got {value}"),
        Err(error) => error,
    }
}

/// `source` evaluates to what `expected` is written as.
#[track_caller]
fn check(source: &str, expected: &str) {
    assert_eq!(eval(source).to_string(), expected, "{source}");
}

fn at(line: u32, column: u32) -> Option<Span> {
    Some(Span { line, column })
}

#[test]
fn reads_what_it_prints() {
    let source = r#"(a "two\n\"words\"" 3 -4.5 .5 +7 :key nil true false (nested ()) 'q - -x)"#;
    let forms = read(source).unwrap();
    assert_eq!(forms.len(), 1);
    assert_eq!(
        forms[0].to_string(),
        r#"(a "two\n\"words\"" 3 -4.5 0.5 7 :key nil true false (nested nil) (quote q) - -x)"#
    );
    // And back again.
    assert_eq!(read(&forms[0].to_string()).unwrap()[0], forms[0]);

    let forms = read("; nothing\n1 ; one\n(2) ;").unwrap();
    assert_eq!(forms.len(), 2);
    assert!(read("  \n; only a comment").unwrap().is_empty());
}

#[test]
fn says_where_text_is_not_a_program() {
    let error = |source: &str| read(source).unwrap_err();

    let unclosed = error("(a\n  (b c");
    assert_eq!(unclosed.kind, ErrorKind::Incomplete);
    assert_eq!(unclosed.span, at(2, 3));
    assert_eq!(unclosed.to_string(), "2:3: this ( is never closed");

    assert_eq!(error("\"abc").kind, ErrorKind::Incomplete);
    assert_eq!(error("'").kind, ErrorKind::Incomplete);

    let stray = error("(a))");
    assert_eq!((stray.kind, stray.span), (ErrorKind::Syntax, at(1, 4)));
    assert_eq!(error("12abc").message, "12abc is not a number");
    assert_eq!(error(r#""a\qb""#).span, at(1, 3));

    let deep = "(".repeat(100_000);
    assert_eq!(error(&deep).message, "lists nested too deeply");
}

#[test]
fn does_arithmetic() {
    check("(+ 1 2 3)", "6");
    check("(+)", "0");
    check("(- 10 3 2)", "5");
    check("(- 4)", "-4");
    check("(* 2 3.5)", "7.0");
    check("(/ 7 2)", "3");
    check("(/ 7 2.0)", "3.5");
    check("(mod 7 3)", "1");
    check("(mod -7 3)", "2");
    check("(mod 7 -3)", "-2");
    check("(< 1 2 3)", "true");
    check("(< 1 3 2)", "false");
    check("(>= 3 3 1.5)", "true");
    check("(= 1 1.0)", "true");
    check("(= '(1 (2 \"x\")) (list 1 (list 2 \"x\")))", "true");
    check("(= 'a 'b)", "false");
    check("(not nil)", "true");
    check("(not 0)", "false");

    assert_eq!(fail("(/ 1 0)").kind, ErrorKind::Arithmetic);
    assert_eq!(fail("(mod 1 0)").kind, ErrorKind::Arithmetic);
    assert_eq!(
        fail("(* 9223372036854775807 2)").kind,
        ErrorKind::Arithmetic
    );
    assert_eq!(fail("(+ 1 \"2\")").message, "expected a number, got \"2\"");
}

#[test]
fn has_the_special_forms() {
    check("(quote (a b))", "(a b)");
    check("'(1 . 2)", "(1 . 2)");
    check("(if nil 1 2)", "2");
    check("(if false 1)", "nil");
    check("(if 0 'zero-holds 'no)", "zero-holds");
    check("(def x 5) (set! x (+ x 1)) x", "6");
    check("(def x)", "x");
    check("(let ((a 1) (b (+ a 1)) c) (list a b c))", "(1 2 nil)");
    check("(do 1 2 3)", "3");
    check("(do)", "nil");
    check("(and 1 2 3)", "3");
    check("(and 1 nil (error \"not reached\"))", "nil");
    check("(and)", "true");
    check("(or nil false 3 (error \"not reached\"))", "3");
    check("(or nil false)", "false");
    check("(cond (false 1) ((= 1 1) 2 3) (true 4))", "3");
    check("(cond (false 1) (7))", "7");
    check("(cond (false 1))", "nil");
    check("(when (< 1 2) 'a 'b)", "b");
    check("(when nil 'a)", "nil");
    check("(unless nil 'a 'b)", "b");
    check(
        "(def i 0) (def total 0)
         (while (< i 5) (set! total (+ total i)) (set! i (+ i 1)))
         total",
        "10",
    );
    check(":key", ":key");

    assert_eq!(fail("(set! nope 1)").kind, ErrorKind::Unbound);
    assert_eq!(fail("(if)").kind, ErrorKind::Syntax);
    assert_eq!(fail("(def 3 4)").message, "def: expected a name, got 3");
    assert_eq!(
        fail("(let (3) 1)").message,
        "let: expected (name value), got 3"
    );
    assert_eq!(fail("(1 2)").message, "1 is not a function");
}

#[test]
fn functions_close_over_where_they_were_written() {
    check("((fn (a b) (+ a b)) 1 2)", "3");
    check(
        "(defn twice (f x) (f (f x))) (twice (fn (n) (* n n)) 3)",
        "81",
    );
    check(
        "(defn tail (a & more) more) (list (tail 1) (tail 1 2 3))",
        "(nil (2 3))",
    );
    check("((fn (& all) all))", "nil");

    // Each counter has its own count, and keeps it between calls.
    check(
        "(defn counter ()
           (let ((count 0))
             (fn () (set! count (+ count 1)) count)))
         (def a (counter))
         (def b (counter))
         (a) (a)
         (list (a) (b))",
        "(3 1)",
    );
    // Lexical, not dynamic: `f` sees the x it was written under.
    check(
        "(def x 'outer)
         (defn f () x)
         (defn g (x) (f))
         (g 'inner)",
        "outer",
    );
    // A def in a body is local to it.
    check("(defn f () (def local 1) local) (f) (def local 2) (f)", "1");
    check("(defn f () (def local 1)) (f) (fn? f)", "true");
    assert_eq!(
        fail("(defn f () (def local 1)) (f) local").kind,
        ErrorKind::Unbound
    );

    check("(def named (fn () 1)) named", "#<fn named>");
    check("(fn () 1)", "#<fn>");
    check("car", "#<native car>");

    assert_eq!(
        fail("(defn f (a b) a) (f 1)").message,
        "f: expected 2 arguments, got 1"
    );
    assert_eq!(
        fail("((fn (a & more) a))").message,
        "fn: expected at least 1 argument, got 0"
    );
    assert_eq!(fail("(car)").message, "car: expected 1 argument, got 0");
    assert_eq!(fail("(fn (a &) a)").kind, ErrorKind::Syntax);
    assert_eq!(
        fail("(fn (a 1) a)").message,
        "fn: a parameter is a name, not 1"
    );
}

#[test]
fn works_on_lists_and_text() {
    check("(list 1 \"a\" 'b)", "(1 \"a\" b)");
    check("(cons 1 '(2 3))", "(1 2 3)");
    check("(cons 1 2)", "(1 . 2)");
    check(
        "(list (first '(1 2)) (rest '(1 2)) (car nil) (cdr nil))",
        "(1 (2) nil nil)",
    );
    check(
        "(list (nth 0 '(a b)) (nth 1 '(a b)) (nth 2 '(a b)) (nth -1 '(a b)))",
        "(a b nil nil)",
    );
    check(
        "(list (length nil) (length '(1 2 3)) (length \"héllo\"))",
        "(0 3 5)",
    );
    check("(append '(1) nil '(2 3))", "(1 2 3)");
    check("(reverse '(1 2 3))", "(3 2 1)");
    check("(map (fn (n) (* n n)) '(1 2 3))", "(1 4 9)");
    check("(map car '((1 2) (3 4)))", "(1 3)");
    check("(filter (fn (n) (> n 1)) '(1 2 3))", "(2 3)");
    check("(reduce + 0 '(1 2 3 4))", "10");
    check("(reduce (fn (all n) (cons n all)) nil '(1 2 3))", "(3 2 1)");
    check("(apply + '(1 2 3))", "6");
    check(
        "(list (nil? nil) (nil? '()) (list? '(1)) (list? 1) (number? 1.5)
               (string? \"\") (symbol? 'a) (fn? car) (fn? (fn () 1)))",
        "(true true true false true true true true true)",
    );
    check(
        "(str \"a\" 1 'b :c \" \" 2.0 nil '(\"x\"))",
        "\"a1b:c 2.0nil(\\\"x\\\")\"",
    );
    check("(str)", "\"\"");

    check(
        "(list (min 3 1 2) (max 3 1 2) (max 1 2.5) (min 4))",
        "(1 3 2.5 4)",
    );
    check("(list (last '(1 2 3)) (last nil))", "(3 nil)");
    check(
        "(list (member? 2 '(1 2)) (member? \"b\" '(\"a\")) (member? 1 nil))",
        "(true false false)",
    );
    check(
        "(list (find-index (fn (n) (> n 1)) '(1 2 3)) (find-index nil? '(1)))",
        "(1 nil)",
    );
    check(
        "(list (lowercase \"MiXed\") (trim \"  a b \\n\") (replace \"a\\tb\" \"\\t\" \"  \"))",
        "(\"mixed\" \"a b\" \"a  b\")",
    );
    check(
        "(list (starts-with? \"+++ a\" \"+\") (ends-with? \"a.rs\" \".md\")
               (contains? \"needle\" \"eed\"))",
        "(true false true)",
    );
    check("(lines \"one\\ntwo\\n\")", "(\"one\" \"two\")");
    check("(split \"a/b/c\" \"/\")", "(\"a\" \"b\" \"c\")");
    check("(join '(\"a\" 1 b) \", \")", "\"a, 1, b\"");
    assert_eq!(fail("(split \"a\" \"\")").kind, ErrorKind::Raised);
    assert_eq!(fail("(min \"a\")").kind, ErrorKind::Type);

    check(
        "(def entry '(:name \"a.rs\" :depth 2 :dir false))
         (list (get entry :name) (get entry :depth) (get entry :dir)
               (get entry :nope) (get entry :nope 'none) (get nil :name))",
        "(\"a.rs\" 2 false nil none nil)",
    );
    assert_eq!(fail("(get 5 :name)").kind, ErrorKind::Type);

    assert_eq!(fail("(length 3)").message, "expected a list, got 3");
    assert_eq!(fail("(length (cons 1 2))").kind, ErrorKind::Type);
    assert_eq!(fail("(car 1)").kind, ErrorKind::Type);
}

#[test]
fn errors_say_where_they_happened() {
    let error = fail("(def x 1)\n(+ x\n   (car 5))");
    assert_eq!(error.kind, ErrorKind::Type);
    assert_eq!(error.span, at(3, 4));
    assert_eq!(error.to_string(), "3:4: expected a list, got 5 (from 2:1)");
    assert_eq!(error.trace, [Span { line: 2, column: 1 }]);

    // In the function, not at the call.
    let error = fail("(defn f (n)\n  (+ n missing))\n\n(f 1)");
    assert_eq!(error.kind, ErrorKind::Unbound);
    assert_eq!(error.to_string(), "2:3: missing is not defined (from 4:1)");

    // A lone name has only the top-level form to go by.
    assert_eq!(fail("1\n  nope").to_string(), "2:3: nope is not defined");

    let error = fail("(when true\n  (error \"bad: \" 'thing))");
    assert_eq!(error.kind, ErrorKind::Raised);
    assert_eq!(error.to_string(), "2:3: bad: thing (from 1:1)");

    // The forms a value was still owed to, from the inside out. The
    // calls on lines 4 and 6 are not: each was the last thing its form
    // did, and had handed over to the function by then.
    let error = fail(
        "(defn inner (n) (car n))
         (defn outer (n)
           (+ 1
              (inner n)))
         (list
           (outer 5))",
    );
    let lines: Vec<u32> = error.trace.iter().map(|span| span.line).collect();
    assert_eq!((error.span.unwrap().line, lines), (1, vec![3, 5]));
    assert_eq!(
        error.to_string(),
        "1:17: expected a list, got 5 (from 5:10)"
    );
    // On one line there is nothing to add.
    assert_eq!(
        fail("(+ 1 (car 5))").to_string(),
        "1:6: expected a list, got 5"
    );

    // What was defined before the error stays defined.
    let mut lisp = Interp::new();
    assert!(
        lisp.eval_str("(def kept 1) (car 5) (def lost 2)", &mut ())
            .is_err()
    );
    assert_eq!(lisp.global("kept"), Some(&Value::Int(1)));
    assert_eq!(lisp.global("lost"), None);
}

#[test]
fn tail_calls_do_not_nest() {
    // A loop of a million turns, written as a function calling itself.
    check(
        "(defn count (n total)
           (if (= n 0) total (count (- n 1) (+ total 1))))
         (count 1000000 0)",
        "1000000",
    );
    // Through cond, when, and, or, let and do, and between two functions.
    check(
        "(defn even? (n) (cond ((= n 0) true) (true (odd? (- n 1)))))
         (defn odd? (n) (and (not (= n 0)) (let ((m (- n 1))) (do (even? m)))))
         (list (even? 100000) (odd? 100000))",
        "(true false)",
    );
}

#[test]
fn deep_recursion_is_an_error_not_a_crash() {
    let source = "(defn depth (n) (if (= n 0) 0 (+ 1 (depth (- n 1)))))";
    // Half the stack a test gets, and an eighth of the main thread's.
    let thread = std::thread::Builder::new().stack_size(1024 * 1024);
    let run = move || {
        let mut lisp = Interp::new();
        lisp.eval_str(source, &mut ()).unwrap();
        assert_eq!(lisp.eval_str("(depth 300)", &mut ()), Ok(Value::Int(300)));

        let error = lisp.eval_str("(depth 100000)", &mut ()).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Limit);
        assert_eq!(error.message, "calls nested too deeply");
        // The interpreter is as good as new afterwards.
        assert_eq!(lisp.eval_str("(depth 300)", &mut ()), Ok(Value::Int(300)));

        // Through a function of the host as well.
        let error = lisp
            .eval_str("(defn m (n) (map m (list n))) (m 1)", &mut ())
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::Limit);
    };
    thread.spawn(run).unwrap().join().unwrap();
}

#[test]
fn a_step_limit_stops_a_runaway_program() {
    let mut lisp = Interp::new();
    lisp.set_step_limit(Some(10_000));
    for source in [
        "(while true)",
        "(while true 1)",
        "(defn spin () (spin)) (spin)",
        "(defn spin (n) (spin (+ n 1))) (spin 0)",
    ] {
        let error = lisp.eval_str(source, &mut ()).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Limit, "{source}");
        assert_eq!(error.message, "stopped after 10000 steps");
    }
    // Each run by the host starts counting afresh.
    for _ in 0..10 {
        let value = lisp.eval_str("(def i 0) (while (< i 1000) (set! i (+ i 1))) i", &mut ());
        assert_eq!(value, Ok(Value::Int(1000)));
    }
}

#[test]
fn the_host_defines_functions_and_calls_back() {
    struct Editor {
        bindings: Vec<(String, String)>,
    }

    let mut lisp = Interp::new();
    lisp.define_native("bind", 2, |call, args| {
        let binding = (args[0].as_str()?.to_string(), args[1].as_str()?.to_string());
        call.host::<Editor>()?.bindings.push(binding);
        Ok(Value::Nil)
    });
    lisp.define("leader", Value::from("<Space>"));

    let mut editor = Editor {
        bindings: Vec::new(),
    };
    let handler = lisp
        .eval_str(
            r#"
            (defn leader-key (key command) (bind (str leader key) command))
            (leader-key "f" "workspace.find_file")
            (leader-key "g" "workspace.toggle_git")
            ; What a click handler would be: kept by the host, called later.
            (fn (name) (bind "click" (str "tree.open " name)))
            "#,
            &mut editor,
        )
        .unwrap();
    assert_eq!(handler.to_string(), "#<fn>");
    lisp.call(&handler, &[Value::from("a.txt")], &mut editor)
        .unwrap();

    let bound = |key: &str, command: &str| (key.to_string(), command.to_string());
    assert_eq!(
        editor.bindings,
        [
            bound("<Space>f", "workspace.find_file"),
            bound("<Space>g", "workspace.toggle_git"),
            bound("click", "tree.open a.txt"),
        ]
    );

    // A value of the host's goes through a program untouched.
    struct Handle(u32);
    lisp.define("handle", Value::foreign(Handle(7)));
    let value = lisp
        .eval_str("(first (list handle 1))", &mut editor)
        .unwrap();
    assert_eq!(value.as_foreign::<Handle>().map(|handle| handle.0), Some(7));
    assert!(value.as_foreign::<Editor>().is_none());
    assert_eq!(value.to_string(), "#<object>");
    assert_eq!(
        lisp.eval_str("(list (= handle handle) (= handle 1))", &mut editor)
            .unwrap()
            .to_string(),
        "(true false)"
    );

    // An error of the host's function is the program's, at the call.
    let error = lisp.eval_str("(bind \"x\"\n  1)", &mut editor).unwrap_err();
    assert_eq!(error.to_string(), "1:1: expected a string, got 1");
    assert_eq!(
        lisp.eval_str("(bind 1)", &mut editor).unwrap_err().message,
        "bind: expected 2 arguments, got 1"
    );
    // The function asks for a host that is not the one it was given.
    let error = lisp.eval_str("(bind \"x\" \"y\")", &mut ()).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Type);
    assert_eq!(
        lisp.call(&Value::Int(1), &[], &mut ()).unwrap_err().message,
        "1 is not a function"
    );
}

#[test]
fn a_long_list_is_no_deeper_than_a_short_one() {
    let numbers = || Value::list((0..1_000_000).map(Value::Int));
    let list = numbers();
    // Comparing, counting and dropping all walk it in a loop.
    assert_eq!(list, numbers());
    assert_eq!(list.iter().count(), 1_000_000);
    let mut lisp = Interp::new();
    lisp.define("numbers", list);
    assert_eq!(
        lisp.eval_str("(length (reverse numbers))", &mut ()),
        Ok(Value::Int(1_000_000))
    );
}

/// Evaluate `source` as the file `origin`.
#[track_caller]
fn file(lisp: &mut Interp, origin: &str, source: &str) -> Value {
    match lisp.eval_file(source, Some(origin), &mut ()) {
        Ok(value) => value,
        Err(error) => panic!("{origin}: {error}"),
    }
}

/// What `source` comes to in `lisp`, or what went wrong, as text.
#[track_caller]
fn run(lisp: &mut Interp, source: &str) -> String {
    match lisp.eval_str(source, &mut ()) {
        Ok(value) => value.to_string(),
        Err(error) => error.into_data().message,
    }
}

const COUNTER: &str = "(module counter :export (bump count))
(def count 0)
(defn step () 1)
(defn bump () (set! count (+ count (step))) count)";

#[test]
fn modules_keep_their_names_apart() {
    let mut lisp = Interp::new();
    assert_eq!(
        file(&mut lisp, "counter.mlisp", COUNTER).to_string(),
        "bump"
    );

    // The forms after it are the module's; the host's are `user`'s.
    assert_eq!(run(&mut lisp, "(def step 'mine) (counter/bump)"), "1");
    assert_eq!(run(&mut lisp, "step"), "mine");
    assert_eq!(run(&mut lisp, "counter/count"), "1");
    assert_eq!(run(&mut lisp, "count"), "count is not defined");
    assert_eq!(lisp.global("step"), Some(&Value::symbol("mine")));

    // Only what it exports can be reached, and changed only with set!.
    assert_eq!(
        run(&mut lisp, "(counter/step)"),
        "counter does not export step"
    );
    assert_eq!(
        run(&mut lisp, "(def counter/count 5)"),
        "counter/count is counter's: set! it there, or define a name of your own"
    );
    assert_eq!(
        run(&mut lisp, "(set! counter/count 10) (counter/bump)"),
        "11"
    );
    assert_eq!(
        run(&mut lisp, "(nope/bump)"),
        "there is no module nope (for nope/bump)"
    );
    // `/` alone is still a name.
    assert_eq!(run(&mut lisp, "(/ 6 2)"), "3");
}

#[test]
fn imports_name_another_module_here() {
    let mut lisp = Interp::new();
    file(&mut lisp, "counter.mlisp", COUNTER);
    file(
        &mut lisp,
        "user.mlisp",
        "(module tally :export (twice))
         (import counter :as c :only (count))
         (defn twice () (c/bump) (c/bump) count)",
    );
    assert_eq!(run(&mut lisp, "(tally/twice)"), "2");
    // An imported name is looked up each time, never copied.
    assert_eq!(
        run(&mut lisp, "(set! counter/count 40) (tally/twice)"),
        "42"
    );
    // Set through the import, it is the exporter's that changes.
    assert_eq!(run(&mut lisp, "(in-module tally) (set! count 0)"), "0");
    assert_eq!(run(&mut lisp, "counter/count"), "0");

    assert_eq!(
        run(&mut lisp, "(import nope)"),
        "import: there is no module nope (is it loaded?)"
    );
    assert_eq!(
        run(&mut lisp, "(import counter :only (step))"),
        "import: counter does not export step"
    );
    assert_eq!(
        run(&mut lisp, "(import counter :all true)"),
        "import: :all is not an option (:as :only)"
    );
    assert_eq!(run(&mut lisp, "(import counter :only (bump)) (bump)"), "1");
}

#[test]
fn a_module_puts_its_own_in_place_of_core_for_itself() {
    let mut lisp = Interp::new();
    file(
        &mut lisp,
        "quiet.mlisp",
        "(module quiet :export (talk loud))
         (defn str (& parts) \"shh\")
         (defn talk () (str 1))
         (defn loud () (core/str 1))",
    );
    assert_eq!(
        run(&mut lisp, "(list (quiet/talk) (quiet/loud) (str 1))"),
        r#"("shh" "1" "1")"#
    );
    // Core's own are not for a program to change.
    assert_eq!(
        run(&mut lisp, "(set! str 5)"),
        "str is core's: (def str ...) to have one of your own"
    );
    assert_eq!(run(&mut lisp, "(def str 5) str"), "5");
    assert_eq!(run(&mut lisp, "(core/list 1)"), "(1)");
}

#[test]
fn a_function_looks_names_up_in_its_own_module_whoever_calls_it() {
    let mut lisp = Interp::new();
    file(
        &mut lisp,
        "hooks.mlisp",
        "(module hooks :export (handler tail call-back))
         (defn secret () 'found)
         (def handler (fn () (list (secret))))
         (defn tail () (secret))
         (defn call-back (f) (f))",
    );
    // As the host calls a hook, with no scope around it.
    for name in ["hooks/handler", "hooks/tail"] {
        let function = lisp.eval_str(name, &mut ()).unwrap();
        let value = lisp.call(&function, &[], &mut ()).unwrap();
        assert!(value.to_string().contains("found"), "{name}: {value}");
    }
    // A function given to the module is looked up in its own: user's.
    assert_eq!(
        run(
            &mut lisp,
            "(def secret 'user) (hooks/call-back (fn () secret))"
        ),
        "user"
    );
}

#[test]
fn a_file_with_no_module_is_part_of_the_one_that_loads_it() {
    let mut lisp = Interp::new();
    lisp.define_native("load-text", 1, |call, args| {
        let source = args[0].as_str()?.to_string();
        call.interp
            .eval_file(&source, Some("part.mlisp"), call.host)
    });
    file(
        &mut lisp,
        "outer.mlisp",
        "(module outer :export (go early))
         (load-text \"(def early 'top)\")
         (defn go () (load-text \"(def late 'inner)\") late)",
    );
    assert_eq!(
        run(&mut lisp, "(list outer/early (outer/go))"),
        "(top inner)"
    );
    assert_eq!(run(&mut lisp, "late"), "late is not defined");

    // Whatever went wrong in a module's file, what comes after is user's.
    let error = lisp
        .eval_file("(module broken)\n(car 5)", Some("broken.mlisp"), &mut ())
        .unwrap_err();
    assert_eq!(error.to_string(), "2:1: expected a list, got 5");
    assert_eq!(run(&mut lisp, "(def after 1) after"), "1");
    assert_eq!(lisp.global("after"), Some(&Value::Int(1)));
    assert_eq!(
        run(&mut lisp, "(in-module broken) after"),
        "after is not defined"
    );
}

#[test]
fn a_module_is_declared_once_first_in_its_file() {
    let mut lisp = Interp::new();
    file(&mut lisp, "counter.mlisp", COUNTER);
    assert_eq!(run(&mut lisp, "(counter/bump)"), "1");
    // Run again, the file declares it again, and defines its names anew.
    file(&mut lisp, "counter.mlisp", COUNTER);
    assert_eq!(run(&mut lisp, "counter/count"), "0");
    let other = lisp
        .eval_file("(module counter)", Some("other.mlisp"), &mut ())
        .unwrap_err();
    assert_eq!(
        other.message,
        "module counter is declared already, by counter.mlisp"
    );
    assert_eq!(
        run(&mut lisp, "(module counter)"),
        "module counter is declared already, by counter.mlisp"
    );

    for (source, said) in [
        ("(module user)", "module: user is no name for a module"),
        ("(module core)", "module: core is no name for a module"),
        (
            "(def x 1) (module late)",
            "module: only the first form of a file declares a module",
        ),
        (
            "(module m :colour 1)",
            "module: :colour is not an option (export description requires med)",
        ),
        ("(module m :export)", "module: expected a value for :export"),
        (
            "(module m :description 5)",
            "module: :description is text, not 5",
        ),
        (
            "(defn f () (in-module counter))\n(f)",
            "in-module: only at the top level",
        ),
    ] {
        assert_eq!(fail(source).message, said, "{source}");
    }
    // The options are data: nothing in them is run.
    check(
        r#"(module m :description "Marks" :med ">=0.3.0"
             :requires ("gh:someone/med-picker") :export (x))
           (def x 1)
           m/x"#,
        "1",
    );
}

#[test]
fn a_function_finds_its_module_by_name_in_another_interpreter() {
    let mut before = Interp::new();
    file(
        &mut before,
        "a.mlisp",
        "(module a :export (get))\n(def secret 'old)\n(defn get () secret)",
    );
    let get = before.eval_str("a/get", &mut ()).unwrap();

    // Declared again after another, the module is elsewhere: the
    // function finds it by its name.
    let mut after = Interp::new();
    file(&mut after, "b.mlisp", "(module b)\n(def secret 'b)");
    file(
        &mut after,
        "a.mlisp",
        "(module a :export (get))\n(def secret 'new)\n(defn get () secret)",
    );
    assert_eq!(after.call(&get, &[], &mut ()), Ok(Value::symbol("new")));

    // Not declared at all, the call is a mistake and nothing worse.
    let mut without = Interp::new();
    let error = without.call(&get, &[], &mut ()).unwrap_err();
    assert_eq!(error.message, "module a is not loaded any more");

    // Not declared yet, the host may load it first, as it may on import.
    let mut later = Interp::new();
    later.set_module_loader(Some(|call, name| {
        if &*name.name() == "a" {
            call.interp.eval_user_file(
                "(module a :export (get))\n(def secret 'loaded)\n(defn get () secret)",
                Some("a.mlisp"),
                call.host,
            )?;
        }
        Ok(())
    }));
    assert_eq!(later.call(&get, &[], &mut ()), Ok(Value::symbol("loaded")));
}

#[test]
fn a_module_says_what_it_is_without_being_run() {
    use crate::{Header, Symbol};
    let source = "; a plugin\n\
                  (module harpoon\n  :description \"Marks files\"\n  :med \">=0.3.0\"\n  \
                  :requires (\"gh:someone/med-picker\")\n  :export (mark jump))\n\
                  (def ran true)\n\
                  (oops";
    let header = Header::read(source).unwrap().unwrap();
    assert_eq!(
        header,
        Header {
            name: Symbol::new("harpoon"),
            description: Some("Marks files".into()),
            med: Some(">=0.3.0".into()),
            requires: vec!["gh:someone/med-picker".into()],
            exports: vec![Symbol::new("mark"), Symbol::new("jump")],
        }
    );
    // Nothing after it was run, or even read.
    let mut lisp = Interp::new();
    assert!(lisp.eval_str("ran", &mut ()).is_err());

    assert_eq!(Header::read("(def x 1)\n(module late)"), Ok(None));
    assert_eq!(Header::read("  ; nothing\n"), Ok(None));
    let wrong = Header::read("(module m :colour \"red\")").unwrap_err();
    assert_eq!(
        wrong.message,
        "module: :colour is not an option (export description requires med)"
    );
    // What is wrong in it is wrong when it runs too.
    assert_eq!(
        lisp.eval_str("(module m :colour \"red\")", &mut ())
            .unwrap_err()
            .message,
        wrong.message
    );
}

#[test]
fn a_file_run_in_user_joins_no_other_module() {
    let mut lisp = Interp::new();
    lisp.define_native("run-plain", 0, |call, _| {
        call.interp
            .eval_user_file("(def plain 'here)", Some("plain.mlisp"), call.host)
    });
    // Run from module a's code, where a file of its own would join a.
    file(&mut lisp, "a.mlisp", "(module a)\n(run-plain)");
    assert_eq!(run(&mut lisp, "plain"), "here");
    assert!(run(&mut lisp, "(in-module a) plain").contains("plain"));
    assert_ne!(run(&mut lisp, "(in-module a) plain"), "here");
    let names: Vec<String> = lisp
        .module_names()
        .iter()
        .map(|name| name.name().to_string())
        .collect();
    assert_eq!(names, ["user", "a"]);
}

#[test]
fn a_modules_exports_are_listed_by_name() {
    let mut lisp = Interp::new();
    file(
        &mut lisp,
        "a.mlisp",
        "(module a :export (zeta alpha))\n(def zeta 1)\n(def alpha 2)\n(def hidden 3)",
    );
    let exports: Vec<String> = lisp
        .module_exports(Symbol::new("a"))
        .unwrap()
        .iter()
        .map(|name| name.name().to_string())
        .collect();
    assert_eq!(exports, ["alpha", "zeta"]);
    assert!(lisp.module_exports(Symbol::new("none")).is_none());
    assert_eq!(lisp.module_exports(Symbol::new("user")), Some(Vec::new()));
}

#[test]
fn a_module_not_there_yet_can_be_loaded_by_the_host_on_import() {
    let mut lisp = Interp::new();
    lisp.set_module_loader(Some(|call, name| {
        if &*name.name() == "later" {
            call.interp.eval_user_file(
                "(module later :export (x))\n(def x 42)",
                Some("later.mlisp"),
                call.host,
            )?;
        }
        Ok(())
    }));
    file(
        &mut lisp,
        "a.mlisp",
        "(module a)\n(import later :only (x))\n(def y x)",
    );
    assert_eq!(run(&mut lisp, "(in-module a) y"), "42");
    // A module the host has none of is not there still.
    assert!(run(&mut lisp, "(import nowhere)").contains("there is no module nowhere"));
}

#[test]
fn calls_inside_calls_get_their_own_arguments() {
    let mut lisp = Interp::new();
    // (twice f x): f of x, then f of that, called by the host.
    lisp.define_native("twice", 2, |call, args| {
        let once = call.apply(&args[0], &[args[1].clone()])?;
        call.apply(&args[0], &[once])
    });
    assert_eq!(
        run(
            &mut lisp,
            "(twice (fn (x) (list x (twice (fn (y) (+ y 1)) 10))) 1)"
        ),
        "((1 12) 12)"
    );
    assert_eq!(
        run(
            &mut lisp,
            "(list (+ 1 (* 2 3)) (list 4 (- 5) (twice - 6)) 7)"
        ),
        "(7 (4 -5 6) 7)"
    );
}

#[test]
fn an_error_among_the_arguments_leaves_the_next_call_right() {
    let mut lisp = Interp::new();
    assert_eq!(
        run(&mut lisp, "(list 1 (car 5) 3)"),
        "expected a list, got 5"
    );
    assert_eq!(run(&mut lisp, "(list 1 2 (list 3 4))"), "(1 2 (3 4))");
    assert_eq!(
        run(
            &mut lisp,
            "(defn f (a b c) (list a b c)) (f 1 (error \"no\") 3)"
        ),
        "no"
    );
    assert_eq!(run(&mut lisp, "(f 1 (f 2 3 4) 5)"), "(1 (2 3 4) 5)");
    assert_eq!(run(&mut lisp, "(f 1 2)"), "f: expected 3 arguments, got 2");
    assert_eq!(run(&mut lisp, "(f (list 1) 2 3)"), "((1) 2 3)");
}

#[test]
fn says_how_many_arguments_a_function_with_more_takes() {
    assert_eq!(
        fail("(defn g (a b & more) a) (g 1)").message,
        "g: expected at least 2 arguments, got 1"
    );
    check("(defn g (a b & more) more) (g 1 2 3 4)", "(3 4)");
}

#[test]
fn compares_only_numbers() {
    for source in ["(< 1 2 \"x\")", "(< 2 1 \"x\")", "(>= \"x\" 1)"] {
        let error = fail(source);
        assert_eq!(error.kind, ErrorKind::Type, "{source}");
        assert!(
            error.message.starts_with("expected a number, got "),
            "{source}"
        );
    }
    assert_eq!(
        fail("(<)").message,
        "<: expected at least 1 argument, got 0"
    );
    check(
        "(list (< 1) (< 1 2 3) (< 1 3 2) (<= 1 1 2) (> 3 2.5 1) (>= 1 2))",
        "(true true false true true false)",
    );
}

#[test]
fn puts_text_together() {
    check("(str)", "\"\"");
    assert_eq!(
        eval("(str \"a\" 1 2.5 :k 'sym nil true '(1 \"b\"))")
            .as_str()
            .unwrap(),
        "a12.5:ksymniltrue(1 \"b\")"
    );
    check("(join '(1 \"a\" b) \"-\")", "\"1-a-b\"");
    check("(join nil \", \")", "\"\"");
    assert_eq!(fail("(join 5 \",\")").message, "expected a list, got 5");
    assert_eq!(fail("(join '(1) 5)").message, "expected a string, got 5");
    assert_eq!(fail("(error \"a\" 1 :k)").message, "a1:k");
}

#[test]
fn counts_lists_and_text() {
    check(
        "(list (length nil) (length '(1 2 3)) (length \"字串\"))",
        "(0 3 2)",
    );
    assert_eq!(
        fail("(length (cons 1 2))").message,
        "expected a list, got (1 . 2)"
    );
    assert_eq!(fail("(length 5)").message, "expected a list, got 5");
}

#[test]
fn calls_the_functions_it_is_given_of_either_kind() {
    check("(map (fn (x) (* x 2)) '(1 2 3))", "(2 4 6)");
    check("(map - '(1 2 3))", "(-1 -2 -3)");
    check("(filter (fn (x) (> x 1)) '(1 2 3))", "(2 3)");
    check("(filter number? '(1 a 2))", "(1 2)");
    check("(reduce (fn (a b) (+ a b)) 0 '(1 2 3))", "6");
    check("(reduce + 0 '(1 2 3))", "6");
    check("(find-index (fn (x) (= x 2)) '(1 2 3))", "1");
    check("(find-index string? '(1 \"a\"))", "1");
    check("(apply (fn (a b) (- a b)) '(5 3))", "2");
    check("(apply + '(1 2 3))", "6");
    assert_eq!(fail("(map car '(1))").message, "expected a list, got 1");
    assert_eq!(
        fail("(map (fn (a b) a) '(1))").message,
        "fn: expected 2 arguments, got 1"
    );
    assert_eq!(
        fail("(apply cons '(1))").message,
        "cons: expected 2 arguments, got 1"
    );
}

#[test]
fn a_slash_makes_a_module_name_only_between_two_names() {
    let mut lisp = Interp::new();
    // Division, and names with a slash at an end, are no module's.
    assert_eq!(run(&mut lisp, "(/ 6 3)"), "2");
    assert_eq!(run(&mut lisp, "a/"), "a/ is not defined");
    assert_eq!(run(&mut lisp, "/b"), "/b is not defined");
    assert_eq!(run(&mut lisp, "(def /b 1) /b"), "1");
    assert_eq!(
        run(&mut lisp, "(def a/ 1)"),
        "a/ is a's: set! it there, or define a name of your own"
    );
    assert_eq!(run(&mut lisp, "(let ((a/ 2) (x/y 3)) (+ a/ x/y))"), "5");
    // core's, by name.
    assert_eq!(run(&mut lisp, "(core/+ 1 2)"), "3");
    assert_eq!(run(&mut lisp, "core/nope"), "nope is not defined in core");
    // The first slash splits it: the rest is the name in the module.
    assert_eq!(run(&mut lisp, "a/b/c"), "there is no module a (for a/b/c)");
    file(&mut lisp, "counter.mlisp", COUNTER);
    assert_eq!(run(&mut lisp, "counter/b/c"), "counter does not export b/c");
    assert_eq!(run(&mut lisp, "(counter/bump)"), "1");
}

#[test]
fn what_a_module_exports_is_looked_up_each_time() {
    let mut lisp = Interp::new();
    file(&mut lisp, "counter.mlisp", COUNTER);
    assert_eq!(run(&mut lisp, "(defn peek () counter/count) (peek)"), "0");
    // Run again, it no longer exports `count`.
    file(
        &mut lisp,
        "counter.mlisp",
        "(module counter :export (bump)) (def count 5)",
    );
    assert_eq!(run(&mut lisp, "(peek)"), "counter does not export count");
    assert_eq!(
        run(&mut lisp, "counter/count"),
        "counter does not export count"
    );
    // An alias given again names the module anew.
    file(
        &mut lisp,
        "other.mlisp",
        "(module other :export (count)) (def count 9)",
    );
    assert_eq!(
        run(
            &mut lisp,
            "(import counter :as c) (defn via () c/bump) (fn? (via))"
        ),
        "true"
    );
    assert_eq!(
        run(&mut lisp, "(import other :as c) (via)"),
        "other does not export bump"
    );
}
