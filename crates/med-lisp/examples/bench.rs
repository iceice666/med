//! How fast the interpreter is: `cargo run -p med-lisp --release --example bench`.
//!
//! Each item is run once to warm up, then a few times; the line it prints
//! is the time of one run, on average, and the steps it took. It is not a
//! test, and sets no bar: the numbers are for comparing before and after a
//! change, on the same machine. `bench name...` runs only the items whose
//! names contain one of the words.

use med_lisp::Interp;
use std::hint::black_box;
use std::time::{Duration, Instant};

struct Item {
    name: &'static str,
    /// Run once, before anything is timed.
    setup: &'static str,
    /// What is timed.
    body: &'static str,
    runs: u32,
}

/// A list of the numbers from 0 to below `n`, as `xs`.
macro_rules! numbers {
    ($n:literal) => {
        concat!(
            "(def xs nil) (let ((i ",
            $n,
            ")) (while (> i 0) (set! i (- i 1)) (set! xs (cons i xs))))"
        )
    };
}

const ITEMS: &[Item] = &[
    Item {
        name: "fib 25",
        setup: "(defn fib (n) (if (< n 2) n (+ (fib (- n 1)) (fib (- n 2)))))",
        body: "(fib 25)",
        runs: 5,
    },
    Item {
        name: "while 1M: < set! +",
        setup: "",
        body: "(let ((i 0)) (while (< i 1000000) (set! i (+ i 1))))",
        runs: 5,
    },
    Item {
        name: "while 1M: core/< core/+",
        setup: "",
        body: "(let ((i 0)) (while (core/< i 1000000) (set! i (core/+ i 1))))",
        runs: 5,
    },
    Item {
        name: "while 1M: inside 6 lets",
        setup: "",
        body: "(let ((a 1)) (let ((b 2)) (let ((c 3)) (let ((d 4)) (let ((e 5)) (let ((f 6))
                 (let ((i 0)) (while (< i 1000000) (set! i (+ i 1))))))))))",
        runs: 5,
    },
    Item {
        name: "tail calls 1M",
        setup: "(defn count-to (n) (if (< n 1000000) (count-to (+ n 1)) n))",
        body: "(count-to 0)",
        runs: 5,
    },
    Item {
        name: "map fn over 10k",
        setup: numbers!("10000"),
        body: "(map (fn (x) (+ x 1)) xs)",
        runs: 50,
    },
    Item {
        name: "map host fn over 10k",
        setup: numbers!("10000"),
        body: "(map number? xs)",
        runs: 50,
    },
    Item {
        name: "str of 5 parts, 100k",
        setup: "",
        body: "(let ((i 0)) (while (< i 100000) (str \"a\" i :k 'sym \"b\") (set! i (+ i 1))))",
        runs: 5,
    },
    Item {
        name: "length of 10k, 1k times",
        setup: numbers!("10000"),
        body: "(let ((i 0)) (while (< i 1000) (length xs) (set! i (+ i 1))))",
        runs: 5,
    },
    Item {
        name: "append one at a time to 2000",
        setup: "",
        body: "(let ((xs nil) (i 0)) (while (< i 2000) (set! xs (append xs (list i))) (set! i (+ i 1))))",
        runs: 5,
    },
    Item {
        name: "nth from the start to 2000",
        setup: numbers!("2000"),
        body: "(let ((i 0)) (while (< i 2000) (nth i xs) (set! i (+ i 1))))",
        runs: 5,
    },
    Item {
        name: "get the last of 6 keys, 100k",
        setup: "(def p '(:a 1 :b 2 :c 3 :d 4 :e 5 :f 6))",
        body: "(let ((i 0)) (while (< i 100000) (get p :f) (set! i (+ i 1))))",
        runs: 5,
    },
    Item {
        name: "get the last of 20 keys, 100k",
        setup: "(def p '(:a 1 :b 2 :c 3 :d 4 :e 5 :f 6 :g 7 :h 8 :i 9 :j 10
                        :k 11 :l 12 :m 13 :n 14 :o 15 :p 16 :q 17 :r 18 :s 19 :t 20))",
        body: "(let ((i 0)) (while (< i 100000) (get p :t) (set! i (+ i 1))))",
        runs: 5,
    },
    Item {
        name: "rows of a panel, 1k",
        // What a layout of a list does for each row: look things up in a
        // plist, put text together, and build the node.
        setup: "(defn row (item index)
                  (let ((name (get item :name)) (size (get item :size)))
                    (list 'row :gap 1
                          (list 'text (str index \" \") :color 'muted)
                          (list 'text name :bold (= index 0))
                          (if (> size 1000) (list 'text (str (/ size 1000) \"k\")) (list 'text (str size))))))
                (def items nil)
                (let ((i 1000))
                  (while (> i 0)
                    (set! i (- i 1))
                    (set! items (cons (list :name (str \"file-\" i \".rs\") :size (* i 37)) items))))",
        body: "(let ((i 0) (left items))
                 (while left (row (first left) i) (set! left (rest left)) (set! i (+ i 1))))",
        runs: 20,
    },
];

/// The source the reader is timed on: the largest example plugin.
const GIT: &str = include_str!("../../../examples/git.mlisp");

fn main() {
    let only: Vec<String> = std::env::args().skip(1).collect();
    let wanted = |name: &str| only.is_empty() || only.iter().any(|word| name.contains(word));

    for item in ITEMS.iter().filter(|item| wanted(item.name)) {
        let mut interp = Interp::new();
        if let Err(error) = interp.eval_str(item.setup, &mut ()) {
            println!("{:<34} setup failed: {error}", item.name);
            continue;
        }
        let body = med_lisp::read(item.body).expect("a bench item reads");
        let run = |interp: &mut Interp| {
            for form in &body {
                black_box(interp.eval(form, &mut ()).expect("a bench item runs"));
            }
        };
        run(&mut interp);
        let steps = interp.steps();
        let started = Instant::now();
        for _ in 0..item.runs {
            run(&mut interp);
        }
        report(item.name, started.elapsed() / item.runs, Some(steps));
    }

    if wanted("read git.mlisp") {
        let read = || black_box(med_lisp::read(GIT).map(|forms| forms.len()));
        read().expect("git.mlisp reads");
        let runs = 20;
        let started = Instant::now();
        for _ in 0..runs {
            let _ = read();
        }
        report("read git.mlisp", started.elapsed() / runs, None);
    }
}

fn report(name: &str, time: Duration, steps: Option<u64>) {
    let ms = time.as_secs_f64() * 1000.0;
    match steps {
        Some(steps) => println!("{name:<34} {ms:>9.3} ms {steps:>10} steps"),
        None => println!("{name:<34} {ms:>9.3} ms"),
    }
}
