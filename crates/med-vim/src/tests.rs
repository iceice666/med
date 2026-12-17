use crate::*;
use med_core::Buffer;

struct Harness {
    buf: Buffer,
    vim: Vim,
    shared: Shared,
    clipboard: MemClipboard,
    lang: Lang,
    effects: Vec<Effect>,
    syntax: Option<Box<dyn SyntaxTree>>,
    viewport: Viewport,
    file: Option<String>,
}

fn syntax_of(syntax: &mut Option<Box<dyn SyntaxTree>>) -> Option<&mut dyn SyntaxTree> {
    match syntax {
        Some(syntax) => Some(&mut **syntax),
        None => None,
    }
}

impl Harness {
    /// `|` in `text` marks the cursor.
    fn new(text: &str) -> Self {
        let cursor = text.chars().position(|c| c == '|').unwrap_or(0);
        let buf = Buffer::new(&text.replacen('|', "", 1));
        let mut vim = Vim::new();
        vim.cursor = cursor;
        let mut shared = Shared::default();
        shared.keymap = Keymap::vim();
        Self {
            buf,
            vim,
            shared,
            clipboard: MemClipboard::default(),
            lang: Lang {
                line_comment: Some("//".into()),
                ..Lang::default()
            },
            effects: Vec::new(),
            syntax: None,
            viewport: Viewport {
                top: 0,
                height: 10,
                scroll_off: 0,
            },
            file: None,
        }
    }

    fn keys(&mut self, keys: &str) -> &mut Self {
        for key in parse_keys(keys) {
            let mut cx = Ctx {
                buf: &mut self.buf,
                shared: &mut self.shared,
                clipboard: &mut self.clipboard,
                viewport: self.viewport,
                lang: &self.lang,
                syntax: syntax_of(&mut self.syntax),
                file: self.file.as_deref(),
            };
            let fx = self.vim.handle_key(key, &mut cx);
            self.effects.extend(fx);
        }
        self
    }

    fn timeout(&mut self) {
        let mut cx = Ctx {
            buf: &mut self.buf,
            shared: &mut self.shared,
            clipboard: &mut self.clipboard,
            viewport: self.viewport,
            lang: &self.lang,
            syntax: syntax_of(&mut self.syntax),
            file: self.file.as_deref(),
        };
        let fx = self.vim.timeout(&mut cx);
        self.effects.extend(fx);
    }

    /// Buffer text with `|` at the cursor, minus the final newline.
    fn state(&self) -> String {
        let mut text: Vec<char> = self.buf.text().chars().collect();
        text.insert(self.vim.cursor, '|');
        text.pop();
        text.into_iter().collect()
    }
}

#[track_caller]
/// An ex command with no range, as it is left to the host.
fn host_ex(line: &str) -> Effect {
    Effect::Ex {
        range: None,
        line: line.to_string(),
    }
}

fn check(before: &str, keys: &str, after: &str) {
    let mut h = Harness::new(before);
    h.keys(keys);
    assert_eq!(h.state(), after, "keys: {keys}");
}

#[test]
fn basic_motions() {
    check("|hello world", "w", "hello |world");
    check("|hello world", "e", "hell|o world");
    check("hello wor|ld", "b", "hello |world");
    check("hello |world", "ge", "hell|o world");
    check("|hello world", "$", "hello worl|d");
    check("hello wor|ld", "0", "|hello world");
    check("  hello wor|ld", "^", "  |hello world");
    check("|a\nb\nc", "G", "a\nb\n|c");
    check("a\nb\n|c", "gg", "|a\nb\nc");
    check("|a\nb\nc", "2G", "a\n|b\nc");
    check("|a.b c", "W", "a.b |c");
    check("|a.b c", "w", "a|.b c");
    check("|ab\n\ncd", "w", "ab\n|\ncd");
    check("ab\n\n|cd", "b", "ab\n|\ncd");
    check("|ab", "l", "a|b");
    check("a|b", "l", "a|b");
    check("|你好 世界", "w", "你好 |世界");
}

#[test]
fn vertical_keeps_goal_column() {
    check("abc|d\nx\nabcdef", "jj", "abcd\nx\nabc|def");
    check("abcd|e\nx\nabcdef", "$jj", "abcde\nx\nabcde|f");
    check("|a\nb", "k", "|a\nb");
}

#[test]
fn find_and_repeat() {
    check("|a,b,c", "f,", "a|,b,c");
    check("|a,b,c", "f,;", "a,b|,c");
    check("|a,b,c", "f,;,", "a|,b,c");
    check("|a,b,c", "t,;", "a,|b,c");
    check("a,b,|c", "F,", "a,b|,c");
    check("|a,b,c", "dt,", "|,b,c");
    check("|a,b,c", "df,", "|b,c");
    check("|a,b,c", "2f,", "a,b|,c");
}

#[test]
fn match_pair_and_paragraphs() {
    check("|(a(b))", "%", "(a(b)|)");
    check("(a(b)|)", "%", "|(a(b))");
    check("x |= f(a)", "%", "x = f(a|)");
    check("|a\nb\n\nc", "}", "a\nb\n|\nc");
    check("a\nb\n\n|c", "{", "a\nb\n|\nc");
}

#[test]
fn delete() {
    check("|hello world", "dw", "|world");
    check("hello |world", "x", "hello |orld");
    check("|a b c d", "2dw", "|c d");
    check("|a b c d", "d2w", "|c d");
    check("x|yz", "D", "|x");
    check("abc |def", "d0", "|def");
    check("abc |def", "d$", "abc| ");
    check("ab|c", "X", "a|c");
    check("|abcd", "3x", "|d");
    check("foo |bar\nbaz", "dw", "foo| \nbaz");
    check("foo |bar", "de", "foo| ");
    check("|a\nb\nc", "dj", "|c");
    check("a\n|b\nc", "dk", "|c");
    check("a\n|b\nc", "dG", "|a");
    check("a\n|b\nc", "dgg", "|c");
}

#[test]
fn linewise() {
    check("|one\ntwo\nthree", "dd", "|two\nthree");
    check("one\ntwo\n|three", "dd", "one\n|two");
    check("|one", "dd", "|");
    check("|one\ntwo\nthree", "2dd", "|three");
    check("on|e\ntwo", "ddp", "two\n|one");
    check("on|e\ntwo", "yyp", "one\n|one\ntwo");
    check("on|e\ntwo", "yyP", "|one\none\ntwo");
    check("on|e\ntwo", "Yjp", "one\ntwo\n|one");
    check("  on|e\ntwo", "ccx<esc>", "  |x\ntwo");
    check("  on|e\ntwo", "Sx<esc>", "  |x\ntwo");
}

#[test]
fn change() {
    check("|foo bar", "cwbaz<esc>", "ba|z bar");
    check("fo|o bar", "cwx<esc>", "fo|x bar");
    check("foo| bar", "cwx<esc>", "foo|xbar");
    check("|foo bar", "c2wx<esc>", "|x");
    check("foo |bar baz", "Cx<esc>", "foo |x");
    check("|abc", "sx<esc>", "|xbc");
    check("|foo.bar", "ciwx<esc>", "|x.bar");
}

#[test]
fn text_objects() {
    check("foo(a, |b)", "ci(x<esc>", "foo(|x)");
    check("foo(a, |b)", "dib", "foo(|)");
    check("foo(a, |b) c", "da(", "foo| c");
    check("say \"hel|lo\" now", "di\"", "say \"|\" now");
    check("say \"hel|lo\" now", "da\"", "say |now");
    check("|say \"hello\" now", "ci\"x<esc>", "say \"|x\" now");
    check("a |foo b", "diw", "a | b");
    check("a |foo b", "daw", "a |b");
    check("a fo|o", "daw", "|a");
    check("[1, [2|, 3]]", "di[", "[1, [|]]");
    check("a <b|c> d", "di<lt>", "a <|> d");
    check("fn x() {\n    a\n    |b\n}", "di{", "fn x() {\n|}");
    check(
        "fn x() {\n    a\n    |b\n}",
        "ci{y<esc>",
        "fn x() {\n    |y\n}",
    );
    check("fn x() {\n|}", "di{", "fn x() {\n|}");
    check("a\n|b\nc\n\nd", "dip", "|\nd");
    check("a\n|b\nc\n\nd", "dap", "|d");
    check("x\n\na\n|b", "dap", "|x");
}

#[test]
fn yank_and_put() {
    check("|abc def", "yiwwP", "abc ab|cdef");
    check("|abc def", "yiwwp", "abc dab|cef");
    check("|ab", "xp", "b|a");
    check("|a b", "ylvp", "|a b");
    check("|a\nb", "yyjVp", "a\n|a");
    check("|ab cd", "yiwwviwp", "ab |ab");
    check("|ab", "\"ayl\"bx\"aP\"bP", "|aab");
    check("|ab", "yl3p", "aaa|ab");
}

#[test]
fn put_from_system_clipboard() {
    let mut h = Harness::new("|ab");
    h.clipboard.0 = Some("XY".into());
    h.keys("p");
    assert_eq!(h.state(), "aX|Yb");

    let mut h = Harness::new("|ab");
    h.clipboard.0 = Some("line\n".into());
    h.keys("p");
    assert_eq!(h.state(), "ab\n|line");

    let mut h = Harness::new("|ab cd");
    h.keys("yiw");
    assert_eq!(h.clipboard.0.as_deref(), Some("ab"));
    h.keys("\"_dw");
    assert_eq!(h.clipboard.0.as_deref(), Some("ab"));
}

#[test]
fn undo_redo() {
    check("|abc", "xu", "|abc");
    check("|abc", "xxu", "|bc");
    check("|abc", "xxuu", "|abc");
    check("|abc", "xxuu<c-r>", "|bc");
    check("|abc", "ixy<esc>u", "|abc");
    check("|abc", "ixy<esc>u<c-r>", "|xyabc");
    check("a|bc", "cwxyz<esc>u", "a|bc");
    check("|a\nb\nc", "ddddu", "|b\nc");
    check("|a\nb", ">>u", "|a\nb");
    check("|a b c", "dw.uu", "|a b c");
}

#[test]
fn dot_repeat() {
    check("|foo bar", "cwbaz<esc>w.", "baz ba|z");
    check("|a\nb\nc", "dd.", "|c");
    check("|a b c", "dw.", "|c");
    check("|abc", "x.", "|c");
    check("|a\nb", "A!<esc>j.", "a!\nb|!");
    check("|a\nb", "ox<esc>.", "a\nx\n|x\nb");
    check("|a\nb", ">>j.", "    a\n    |b");
    // Motions in between must not clobber the repeatable change.
    check("|a b c d", "dwwl0.", "|c d");
}

#[test]
fn insert_mode() {
    check("|abc", "ix<esc>", "|xabc");
    check("|abc", "ax<esc>", "a|xbc");
    check("a|bc", "Ix<esc>", "|xabc");
    check("|abc", "Ax<esc>", "abc|x");
    check("|a", "ob<esc>", "a\n|b");
    check("|a", "Ob<esc>", "|b\na");
    check("  |a", "ob<esc>", "  a\n  |b");
    check("|", "i<tab>x<bs><bs><esc>", "|");
    check("|", "ia<cr>b<esc>", "a\n|b");
    check("ab|c", "i<bs><bs><bs><esc>", "|c");
    check("a\n|b", "i<bs><esc>", "|ab");
    check("|foo bar", "A<c-w><esc>", "foo| ");
    check("|ab", "i<right>x<esc>", "a|xb");
}

#[test]
fn auto_indent() {
    check("|if x {", "A<cr>y<esc>", "if x {\n    |y");
    check("|if x {}", "$i<cr>y<esc>", "if x {\n    |y\n}");
    check("|if x {", "oy<esc>", "if x {\n    |y");
    check("    |a", "A<cr><cr>b<esc>", "    a\n\n    |b");
    // Unused auto-indent is removed on escape.
    check("    |a", "o<esc>", "    a\n|");
    check("|if x {", "oa<cr>}<esc>", "if x {\n    a\n|}");
}

#[test]
fn visual() {
    check("|abc def", "vld", "|c def");
    check("|abc def", "ved", "| def");
    check("|a\nb\nc", "Vjd", "|c");
    check("|abc def", "viwc!<esc>", "|! def");
    check("abc |def", "vbd", "|ef");
    check("|abc", "vly", "|abc");
    check("|abc", "vlU", "|ABc");
    check("|a\nb\nc", "VjJ", "a| b\nc");
    check("|abc", "vlrx", "|xxc");
    check("|a\nb", "Vj>", "    |a\n    b");
    check("abc |def ghi", "vo", "abc |def ghi");
    check("|abc", "v<esc>x", "|bc");
    check("|a\nb\nc", "jVkd", "|c");
    check("|ab cd", "vey$vp", "ab c|ab");
}

#[test]
fn case_and_misc() {
    check("|abc d", "gUiw", "|ABC d");
    check("|ABC d", "guiw", "|abc d");
    check("|aBc", "g~~", "|AbC");
    check("|abc", "~~", "AB|c");
    check("|a\n  b", "J", "a| b");
    check("|a\n  b", "gJ", "a|  b");
    check("|a\nb\nc", "3J", "a b| c");
    check("|abc", "rx", "|xbc");
    check("|abc", "3rx", "xx|x");
    check("|abc", "4rx", "|abc");
    check("|a", ">>", "    |a");
    check("      |a", "<<", "  |a");
    check("|a\nb", ">j", "    |a\n    b");
}

#[test]
fn comments() {
    check("|a\nb", "gcc", "|// a\nb");
    check("|// a\nb", "gcc", "|a\nb");
    check("|a\n  b", "gcj", "|// a\n//   b");
    check("  |a\n  b", "Vjgc", "  |// a\n  // b");
    check("  |// a\n  // b", "gcj", "  |a\n  b");
}

#[test]
fn gj_and_gk_go_by_rows_of_the_screen() {
    // Rows of 4 cells: `abcd` `efgh` `ij`, then `xy`, then `lmnopq` as
    // `lmno` `pq`.
    let wrapped = |text: &str, keys: &str| {
        let mut h = Harness::new(text);
        h.lang.wrap = Some(4);
        h.keys(keys);
        h.state()
    };
    let text = "a|bcdefghij\nxy\nlmnopq";
    assert_eq!(wrapped(text, "gj"), "abcde|fghij\nxy\nlmnopq");
    assert_eq!(wrapped(text, "gjgj"), "abcdefghi|j\nxy\nlmnopq");
    assert_eq!(wrapped(text, "2gj"), "abcdefghi|j\nxy\nlmnopq");
    // On to the next line, and back up the rows of this one.
    assert_eq!(wrapped(text, "3gj"), "abcdefghij\nx|y\nlmnopq");
    assert_eq!(wrapped(text, "3gjgk"), "abcdefghi|j\nxy\nlmnopq");
    // The cell kept through a row too short for it.
    let text = "ab|cdefghij\nxy\nlmnopq";
    assert_eq!(wrapped(text, "4gj"), "abcdefghij\nxy\nlm|nopq");
    assert_eq!(wrapped(text, "gjgjgjgj"), "abcdefghij\nxy\nlm|nopq");
    // At the edges, nowhere to go.
    assert_eq!(wrapped(text, "gk"), "ab|cdefghij\nxy\nlmnopq");
    // After an operator: from the cursor to that place, not lines.
    assert_eq!(wrapped("a|bcdefghij\nxy", "dgj"), "a|fghij\nxy");
    // Where nothing wraps, `j` and `k`, lines and all.
    check("a|bc\nde\nfg", "gj", "abc\nd|e\nfg");
    check("a|bc\nde\nfg", "dgj", "|fg");
}

#[test]
fn a_closed_fold_is_one_line() {
    // `{` on line 1 folds lines 2 and 3 away.
    let folded = |text: &str, keys: &str| {
        let mut h = Harness::new(text);
        h.lang.hidden = Hidden::new(vec![(2, 3)]);
        h.keys(keys);
        h.state()
    };
    let text = "a|a\nb {\nc\nd\n}\ne";
    assert_eq!(folded(text, "j"), "aa\nb| {\nc\nd\n}\ne");
    assert_eq!(folded(text, "jj"), "aa\nb {\nc\nd\n|}\ne");
    assert_eq!(folded(text, "2j"), "aa\nb {\nc\nd\n|}\ne");
    assert_eq!(folded(text, "Gk"), "aa\nb {\nc\nd\n|}\ne");
    assert_eq!(folded(text, "Gkk"), "aa\n|b {\nc\nd\n}\ne");
    // Whole lines take in all of a closed fold: `dd`, a count, `j` after
    // an operator, and a selection of lines.
    assert_eq!(folded(text, "jdd"), "aa\n|}\ne");
    assert_eq!(folded(text, "j2dd"), "aa\n|e");
    assert_eq!(folded(text, "dj"), "|}\ne");
    assert_eq!(folded(text, "Gkdk"), "aa\n|e");
    assert_eq!(folded(text, "jVd"), "aa\n|}\ne");
    assert_eq!(folded(text, "jyyGp"), "aa\nb {\nc\nd\n}\ne\n|b {\nc\nd");
    // What is not whole lines is as it is.
    assert_eq!(folded(text, "jx"), "aa\nb|{\nc\nd\n}\ne");
    // Where lines wrap, `gj` too.
    let mut h = Harness::new("b| {\nc\nd\n}");
    h.lang.hidden = Hidden::new(vec![(1, 2)]);
    h.lang.wrap = Some(8);
    h.keys("gj");
    assert_eq!(h.state(), "b {\nc\nd\n|}");
    // Paging counts a fold as a line, and so does the view it scrolls.
    let text: String = (0..30).map(|n| format!("{n}\n")).collect();
    // Ten lines on screen: 0 to 19 with 2 to 11 hidden.
    let mut h = Harness::new(&text);
    h.lang.hidden = Hidden::new(vec![(2, 11)]);
    h.viewport.height = 20;
    h.keys("<C-d>");
    assert_eq!(h.buf.line_of(h.vim.cursor), 15);
    assert_eq!(h.effects, [Effect::Scroll(Scroll::Lines(5))]);
    // `L` and `M` by lines on screen.
    let line = |keys: &str| {
        let mut h = Harness::new(&text);
        h.lang.hidden = Hidden::new(vec![(2, 11)]);
        h.viewport.height = 20;
        h.keys(keys);
        h.buf.line_of(h.vim.cursor)
    };
    assert_eq!(line("L"), 19);
    assert_eq!(line("M"), 14);
    assert_eq!(line("2H"), 1);
    assert_eq!(line("3H"), 12);
}

#[test]
fn screen_motions_keep_the_scroll_margin() {
    let text: String = (0..30).map(|n| format!("{n}\n")).collect();
    let line = |h: &Harness| h.buf.line_of(h.vim.cursor);
    let at = |top: usize, keys: &str| {
        let mut h = Harness::new(&text);
        h.viewport = Viewport {
            top,
            height: 10,
            scroll_off: 2,
        };
        h.vim.cursor = h.buf.line_start(top + 4);
        h.keys(keys);
        line(&h)
    };
    // Lines 10 to 19 on screen: `H` and `L` stop two lines in.
    assert_eq!(at(10, "H"), 12);
    assert_eq!(at(10, "L"), 17);
    // A count further in than that goes there.
    assert_eq!(at(10, "4H"), 13);
    assert_eq!(at(10, "4L"), 16);
    // An edge that is the file's own: the view can go no further.
    assert_eq!(at(0, "H"), 0);
    assert_eq!(at(20, "L"), 29);
}

#[test]
fn search() {
    check("|a\nfoo\nb\nfoo", "/foo<cr>", "a\n|foo\nb\nfoo");
    check("|a\nfoo\nb\nfoo", "/foo<cr>n", "a\nfoo\nb\n|foo");
    check("|a\nfoo\nb\nfoo", "/foo<cr>nn", "a\n|foo\nb\nfoo");
    check("|a\nfoo\nb\nfoo", "/foo<cr>N", "a\nfoo\nb\n|foo");
    check("a\nfoo\nb\n|foo", "?foo<cr>", "a\n|foo\nb\nfoo");
    check("|foo x foo", "*", "foo x |foo");
    check("foo x |foo", "#", "|foo x foo");
    check("|foo foobar foo", "*", "foo foobar |foo");
    // As vim's with 'ignorecase': whatever the case of the word.
    check("|Foo x FOO", "*", "Foo x |FOO");
    check("foo x |Foo", "#", "|foo x Foo");
    check("|Foo x foo x FOO", "**", "Foo x foo x |FOO");
    check("|a b", "/zzz<cr>", "|a b");
    check("|x Foo foo", "/foo<cr>", "x |Foo foo");
    check("|x Foo foo", "/Foo<cr>n", "x |Foo foo");
}

#[test]
fn ex_commands() {
    check("|foo foo foo", ":s/foo/bar/g<cr>", "|bar bar bar");
    check("|foo foo foo", ":s/foo/bar<cr>", "|bar foo foo");
    check("|a\na\na", ":%s/a/b/<cr>", "b\nb\n|b");
    check("|a\na\na", ":2,3s/a/b/<cr>", "a\nb\n|b");
    check("|a\na\na", "Vj:s/a/b/<cr>", "b\n|b\na");
    check("|ab", ":s/\\(a\\)\\(b\\)/x/<cr>", "|ab");
    check("|ab", ":s/(a)(b)/\\2\\1/<cr>", "|ba");
    check("|a\nb\nc", ":3<cr>", "a\nb\n|c");
    check("|a\nb\nc", ":$<cr>", "a\nb\n|c");
    check("|a\nb\nc", ":2,3d<cr>", "|a");
    check("|a\nb\nc", ":x<bs><bs>", "|a\nb\nc");

    let mut h = Harness::new("|a");
    h.keys(":w foo.txt<cr>");
    assert_eq!(h.effects, vec![host_ex("w foo.txt")]);
    assert_eq!(h.vim.mode, Mode::Normal);
}

#[test]
fn the_engines_ex_names_are_its_own() {
    for name in EX_NAMES {
        let mut h = Harness::new("|a\nb");
        h.keys(&format!(":{name}<cr>"));
        assert_eq!(h.effects, vec![], ":{name} was left to the host");
    }
}

#[test]
fn the_host_replaces_the_command_line() {
    let mut h = Harness::new("|a");
    h.vim.set_cmdline_text("ignored");
    assert_eq!(h.vim.cmdline(), None);
    h.keys(":wr");
    h.vim.set_cmdline_text("write");
    assert_eq!(h.vim.cmdline(), Some((':', "write")));
    h.keys("<cr>");
    assert_eq!(h.effects, vec![host_ex("write")]);
}

#[test]
fn the_command_line_is_edited_at_its_cursor() {
    let mut h = Harness::new("|a");
    h.keys(":wrte<left><left>i");
    assert_eq!(h.vim.cmdline(), Some((':', "write")));
    assert_eq!(h.vim.cmdline_cursor(), Some(3));
    h.keys("<home>x<del><end><bs>e<left><right>!");
    assert_eq!(h.vim.cmdline(), Some((':', "xrite!")));
    h.keys("<c-b><right><right><c-u>");
    assert_eq!(h.vim.cmdline(), Some((':', "ite!")));
    h.keys("<c-e> a b<left><left><c-w>");
    assert_eq!(h.vim.cmdline(), Some((':', "ite!  b")));
    assert_eq!(h.vim.cmdline_cursor(), Some(5));
    // Past either end, nothing to move over; wide chars move as one.
    h.keys("<c-u><left>é<left><left><del>");
    assert_eq!(h.vim.cmdline(), Some((':', " b")));
    h.keys("<esc>");

    // Completed from outside: the cursor goes to its end.
    h.keys(":wr<left>");
    h.vim.set_cmdline_text("write");
    assert_eq!(h.vim.cmdline_cursor(), Some(5));
}

#[test]
fn the_command_line_recalls_its_history() {
    let mut h = Harness::new("|a\na\na");
    h.keys(":foo<cr>:bar 1<cr>:foo 2<cr>/a<cr>");
    let ex = |e: &Effect| matches!(e, Effect::Ex { .. });
    assert_eq!(h.effects.iter().filter(|e| ex(e)).count(), 3);

    // Back through them all, newest first, then forward to what was typed.
    h.keys(":x<c-p>");
    assert_eq!(h.vim.cmdline(), Some((':', "foo 2")));
    h.keys("<c-p><c-p><c-p>");
    assert_eq!(h.vim.cmdline(), Some((':', "foo")), "stops at the oldest");
    h.keys("<down><down><down>");
    assert_eq!(h.vim.cmdline(), Some((':', "x")));
    h.keys("<esc>");

    // `Up` keeps to the lines that start as the typed one does.
    h.keys(":fo<up>");
    assert_eq!(h.vim.cmdline(), Some((':', "foo 2")));
    assert_eq!(h.vim.cmdline_cursor(), Some(5));
    h.keys("<up>");
    assert_eq!(h.vim.cmdline(), Some((':', "foo")));
    // An edit ends the walk: the next `Up` looks for the new line.
    h.keys("<bs><bs><bs>b<up>");
    assert_eq!(h.vim.cmdline(), Some((':', "bar 1")));
    h.keys("<esc>");

    // Run again, a line moves to the newest.
    h.keys(":foo<cr>:<up>");
    assert_eq!(h.vim.cmdline(), Some((':', "foo")));
    h.keys("<esc>");

    // Searches have their own.
    h.keys("?<up>");
    assert_eq!(h.vim.cmdline(), Some(('?', "a")));
}

#[test]
fn effects() {
    let mut h = Harness::new("|a");
    h.keys("zzzt<c-e>");
    assert_eq!(
        h.effects,
        vec![
            Effect::Scroll(Scroll::Center),
            Effect::Scroll(Scroll::Top),
            Effect::Scroll(Scroll::Lines(1)),
        ]
    );

    let text = (0..50)
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    let mut h = Harness::new(&format!("|{text}"));
    h.keys("<c-d>");
    assert_eq!(h.buf.line_of(h.vim.cursor), 5);
    assert_eq!(h.effects, vec![Effect::Scroll(Scroll::Lines(5))]);
    h.keys("L");
    assert_eq!(h.buf.line_of(h.vim.cursor), 9);
}

#[test]
fn typed_text_and_paste() {
    let mut h = Harness::new("|if x {");
    h.keys("A");
    let mut cx = Ctx {
        buf: &mut h.buf,
        shared: &mut h.shared,
        clipboard: &mut h.clipboard,
        viewport: Viewport {
            top: 0,
            height: 10,
            scroll_off: 0,
        },
        lang: &h.lang,
        syntax: None,
        file: None,
    };
    h.vim.type_text("\n好", &mut cx);
    h.vim.paste("\n  }\n", &mut cx);
    h.keys("<esc>");
    assert_eq!(h.state(), "if x {\n    好\n  }\n|");
    h.keys("u");
    assert_eq!(h.state(), "|if x {");
}

#[test]
fn pending_display_and_selection() {
    let mut h = Harness::new("|abc def");
    h.keys("\"a2d");
    assert_eq!(h.vim.pending_display(), "\"a2d");
    assert!(h.vim.has_pending());
    h.keys("<esc>vl");
    assert_eq!(h.vim.selection(&h.buf), Some((0, 2)));
    h.keys("V");
    assert_eq!(h.vim.selection(&h.buf), Some((0, 8)));
}

#[test]
fn says_what_a_half_typed_command_waits_for() {
    let mut h = Harness::new("|abc def");
    let pending = |h: &Harness| {
        let pending = h.vim.pending_keys()?;
        Some((pending.mode, pending.keys, pending.typed, pending.awaiting))
    };
    let text = String::from;
    assert_eq!(pending(&h), None);

    // The start of a binding: what follows is looked up after it.
    h.keys("g");
    assert_eq!(
        pending(&h),
        Some((MapMode::Normal, text("g"), text("g"), None))
    );
    h.keys("<esc>");
    assert_eq!(pending(&h), None);

    // After a count and an operator, any motion: no keys of one yet.
    h.keys("2d");
    assert_eq!(
        pending(&h),
        Some((MapMode::Operator, text(""), text("2d"), None))
    );
    h.keys("g");
    assert_eq!(
        pending(&h),
        Some((MapMode::Operator, text("g"), text("2dg"), None))
    );
    h.keys("<esc>");

    // Keys taken as they are, not looked up.
    for (keys, mode, awaiting) in [
        ("\"", MapMode::Normal, Awaiting::Register),
        ("f", MapMode::Normal, Awaiting::Char),
        ("r", MapMode::Normal, Awaiting::Char),
        ("di", MapMode::Operator, Awaiting::TextObject),
    ] {
        h.keys(keys);
        assert_eq!(
            pending(&h),
            Some((mode, text(""), text(keys), Some(awaiting))),
            "{keys}"
        );
        h.keys("<esc>");
        assert_eq!(pending(&h), None, "{keys}");
    }

    // A visual selection has a table of its own.
    h.keys("vg");
    assert_eq!(pending(&h).map(|pending| pending.0), Some(MapMode::Visual));
    h.keys("<esc><esc>");

    // In insert mode, a key held back as the start of a binding.
    h.shared.keymap.bind(MapMode::Insert, "jk", "insert.escape");
    h.keys("ij");
    assert_eq!(
        pending(&h),
        Some((MapMode::Insert, text("j"), text("j"), None))
    );
    h.keys("k");
    assert_eq!(pending(&h), None);
}

fn command(name: &str, count: Option<usize>) -> Effect {
    Effect::Command {
        name: name.to_string(),
        count,
    }
}

#[test]
fn host_commands() {
    let mut h = Harness::new("|abc");
    let keymap = &mut h.shared.keymap;
    keymap.bind(MapMode::Normal, "gd", "editor.goto_definition");
    keymap.bind(MapMode::Normal, "]d", "editor.next_diagnostic");
    keymap.bind(MapMode::Visual, "K", "editor.hover");
    keymap.bind(MapMode::Insert, "<C-n>", "editor.complete");
    assert_eq!(
        keymap.command(MapMode::Normal, "gd"),
        Some("editor.goto_definition")
    );

    h.keys("gd3]dvK<esc>i<c-n>x<esc>");
    assert_eq!(
        h.effects,
        vec![
            command("editor.goto_definition", None),
            command("editor.next_diagnostic", Some(3)),
            command("editor.hover", None),
            command("editor.complete", None),
        ]
    );
    assert_eq!(h.state(), "|xabc");
    // The rest of `g` still works, and an unbound `g` combination is dropped.
    h.keys("$gg");
    assert_eq!(h.state(), "|xabc");
    h.keys("gzx");
    assert_eq!(h.state(), "|abc");
}

#[test]
fn a_buffers_own_keys() {
    let mut h = Harness::new("a |b c\nd e");
    let keymap = &mut h.shared.keymap;
    keymap.bind_in(Some("list"), MapMode::Normal, "x", "motion.line_end");
    keymap.bind_in(Some("list"), MapMode::Normal, "gf", "motion.down");
    keymap.bind_in(Some("list"), MapMode::Insert, "<CR>", "insert.escape");
    assert!(keymap.has_table("list"));

    // A buffer in no table has the mode's keys only.
    h.keys("x");
    assert_eq!(h.state(), "a | c\nd e");
    h.keys("u");

    // In one, its keys come first; what it does not know is the mode's.
    h.vim.tables = vec!["list".into()];
    h.keys("x");
    assert_eq!(h.state(), "a b |c\nd e");
    h.keys("gf");
    assert_eq!(h.state(), "a b c\nd |e");
    h.keys("gg");
    assert_eq!(h.state(), "|a b c\nd e");
    h.keys("dw");
    assert_eq!(h.state(), "|b c\nd e");
    h.keys("i<CR>");
    assert_eq!(h.vim.mode, Mode::Normal);
    assert_eq!(h.state(), "|b c\nd e");

    // An earlier table has the say over a later one.
    let keymap = &mut h.shared.keymap;
    keymap.bind_in(Some("deep"), MapMode::Normal, "x", "edit.delete_char");
    h.vim.tables = vec!["deep".into(), "list".into()];
    h.keys("x");
    assert_eq!(h.state(), "| c\nd e");

    // A half-typed binding says which tables it is looked up in.
    h.keys("g");
    let pending = h.vim.pending_keys().unwrap();
    assert_eq!(pending.tables, ["deep", "list"]);
    h.keys("<esc>");

    assert!(
        h.shared
            .keymap
            .unbind_in(Some("list"), MapMode::Normal, "x")
    );
    assert!(
        !h.shared
            .keymap
            .unbind_in(Some("nope"), MapMode::Normal, "x")
    );
    let next = h
        .shared
        .keymap
        .next_keys_in(Some("list"), MapMode::Normal, "g");
    assert_eq!(next.len(), 1);
}

#[test]
fn rebinding() {
    // Any key can be an operator; doubling it still means "this line".
    let mut h = Harness::new("a |b c\nd");
    for mode in [MapMode::Normal, MapMode::Operator] {
        h.shared.keymap.bind(mode, "Q", "operator.delete");
        h.shared.keymap.bind(mode, "<Space>e", "motion.line_end");
    }
    h.keys("Qw");
    assert_eq!(h.state(), "a |c\nd");
    h.keys("Q<space>e");
    assert_eq!(h.state(), "a| \nd");
    h.keys("QQ");
    assert_eq!(h.state(), "|d");

    // Unbound keys are dead, in every table they were removed from.
    let mut h = Harness::new("|abc");
    assert!(h.shared.keymap.unbind(MapMode::Normal, "x"));
    assert!(!h.shared.keymap.unbind(MapMode::Normal, "x"));
    h.keys("x");
    assert_eq!(h.state(), "|abc");
    h.shared.keymap.bind(MapMode::Normal, "x", "motion.right");
    h.keys("xdx");
    assert_eq!(h.state(), "a|bc");

    // An empty keymap leaves only typing — and no way out of insert mode.
    let mut h = Harness::new("|abc");
    h.shared.keymap = Keymap::empty();
    h.keys("xdd");
    assert_eq!(h.state(), "|abc");
    // But `:` opens the command line, for keys to be bound from there,
    // until the first binding of normal mode.
    h.keys(":");
    assert_eq!(h.vim.mode, Mode::Command);
    h.keys("<esc>");
    assert_eq!(h.vim.mode, Mode::Normal);
    h.shared
        .keymap
        .bind(MapMode::Normal, "x", "edit.delete_char");
    h.keys(":");
    assert_eq!(h.vim.mode, Mode::Normal);
    assert!(h.shared.keymap.unbind(MapMode::Normal, "x"));
    h.shared.keymap.bind(MapMode::Normal, "i", "mode.insert");
    h.keys("ix<esc>");
    assert_eq!(h.vim.mode, Mode::Insert);
    assert_eq!(h.state(), "x|abc");
}

#[test]
fn shorter_binding_inside_a_longer_one() {
    // `space` moves right, but also starts a leader binding.
    let mut h = Harness::new("|abcd");
    h.shared
        .keymap
        .bind(MapMode::Normal, "<Space>f", "workspace.find_file");
    h.keys("<space>");
    assert_eq!(h.state(), "|abcd");
    assert_eq!(h.vim.pending_display(), "<Space>");
    assert!(h.vim.wants_timeout(&h.shared));
    h.keys("f");
    assert_eq!(h.effects, vec![command("workspace.find_file", None)]);
    assert!(!h.vim.has_pending());

    // Another key: `space` runs as itself, then that key.
    h.keys("<space>x");
    assert_eq!(h.state(), "a|cd");
    // No key at all: the host's timer settles it.
    h.keys("<space>");
    h.timeout();
    assert_eq!(h.state(), "ac|d");
    assert!(!h.vim.has_pending());

    // A prefix that is nothing by itself just waits; escape abandons it.
    h.keys("g");
    assert!(h.vim.has_pending() && !h.vim.wants_timeout(&h.shared));
    h.timeout();
    assert!(h.vim.has_pending());
    h.keys("<esc>x");
    assert_eq!(h.state(), "a|c");
}

#[test]
fn keys_mapped_to_keys() {
    let mut h = Harness::new("ab |cd ef\ngh");
    h.shared.keymap.bind_keys(MapMode::Normal, "Y", "y$");
    h.shared.keymap.bind_keys(MapMode::Normal, "Q", "dw");
    h.keys("YP");
    assert_eq!(h.state(), "ab cd e|fcd ef\ngh");
    // A count goes to the first mapped command; `.` repeats the mapping.
    h.keys("0Q.");
    assert_eq!(h.state(), "|efcd ef\ngh");
    h.keys("u2Q");
    assert_eq!(h.state(), "|ef\ngh");

    // The result is mapped again, so a mapping can lead back to itself.
    let mut h = Harness::new("|abc");
    h.shared.keymap.bind_keys(MapMode::Normal, "x", "lx");
    h.keys("x");
    assert_eq!(h.vim.message.as_deref(), Some("Key mapping never ends"));
    assert!(!h.vim.has_pending());
    assert_eq!(h.state(), "ab|c");
}

#[test]
fn insert_mode_mappings() {
    let mut h = Harness::new("|");
    h.shared.keymap.bind(MapMode::Insert, "jk", "insert.escape");
    h.shared
        .keymap
        .bind(MapMode::Insert, "<C-a>", "insert.home");
    h.keys("ijk");
    assert_eq!(h.vim.mode, Mode::Normal);
    assert_eq!(h.state(), "|");

    // `j` is held back until the next key shows it is not `jk`.
    h.keys("ij");
    assert_eq!(h.state(), "|");
    h.keys("a");
    assert_eq!(h.state(), "ja|");
    h.keys("jjk");
    assert_eq!(h.vim.mode, Mode::Normal);
    assert_eq!(h.state(), "ja|j");

    // …or until the host gives up waiting.
    h.keys("aj");
    assert!(h.vim.wants_timeout(&h.shared));
    h.timeout();
    assert_eq!(h.state(), "jajj|");
    h.keys("<c-a>x<esc>");
    assert_eq!(h.state(), "|xjajj");

    // Pasted text is not typing, and is never mapped.
    let mut cx = Ctx {
        buf: &mut h.buf,
        shared: &mut h.shared,
        clipboard: &mut h.clipboard,
        viewport: Viewport {
            top: 0,
            height: 10,
            scroll_off: 0,
        },
        lang: &h.lang,
        syntax: None,
        file: None,
    };
    h.vim.handle_key(Key::Char('i'), &mut cx);
    h.vim.paste("jk", &mut cx);
    assert_eq!(h.vim.mode, Mode::Insert);
    assert_eq!(h.buf.text(), "jkxjajj\n");
}

#[test]
fn every_builtin_command_runs() {
    // Bind each command to a key in each table and press it: none may
    // panic, wherever it is used.
    for name in command_names() {
        for mode in MapMode::ALL {
            let mut h = Harness::new("fn main() {\n    let |x = (1, \"two\");\n}\n\nend");
            h.shared.keymap.bind(mode, "<C-q>", name);
            let lead = match mode {
                MapMode::Normal => "",
                MapMode::Visual => "v",
                MapMode::Operator => "d",
                MapMode::Insert => "i",
            };
            h.keys(lead).keys("<c-q>").keys("w<esc><esc>");
        }
    }
}

#[test]
fn marks() {
    check("|a\nb\nc", "majjmb'a", "|a\nb\nc");
    check("a\n  b|x\nc", "mzgg`z", "a\n  b|x\nc");
    check("a\n  b|x\nc", "mzgg'z", "a\n  |bx\nc");
    // Where the last jump left from.
    check("|a\nb\nc", "G``", "|a\nb\nc");
    check("a\n|b\nc\nd", "majd'a", "a\n|d");
    check("|foo bar", "wmb0d`b", "|bar");
    // A mark stays on its text when lines come and go above it.
    check("|x\nfoo bar", "jwmaggOnew<Esc>`a", "new\nx\nfoo |bar");
    check("|x\nfoo bar", "jwmaggdd`a", "foo |bar");

    let mut h = Harness::new("|a");
    h.keys("'q");
    assert_eq!(h.vim.message.as_deref(), Some("Mark q is not set"));
}

#[test]
fn macros() {
    check("|a\nb\nc", "qqA!<Esc>jq@q@@", "a!\nb!\nc|!");
    check("|1\n2\n3\n4", "qaxjq3@a", "\n\n\n|");
    // `.` repeats the last change of the macro, not the macro.
    check("|ab cd ef", "qqdwq@q.", "|");

    let mut h = Harness::new("|ab cd");
    assert_eq!(h.vim.recording(), None);
    h.keys("qq");
    assert_eq!(h.vim.recording(), Some('q'));
    h.keys("dwq");
    assert_eq!(h.vim.recording(), None);
    // The keys are in the register, to look at and to put.
    assert_eq!(h.shared.register('q').unwrap().text, "dw");
    h.keys("u@q");
    assert_eq!(h.state(), "|cd");
    // Each command of a macro is undone by itself.
    check("|a b c d", "qqdwdwq@qu", "|d");

    // Keys yanked from the text run as a macro too.
    check("|dw\nfoo bar", "\"ayiwj@a", "dw\n|bar");
    // One that runs another.
    check("|a b c d", "qadwqqb@ax<Esc>q@b", "|");
    // One that runs itself is stopped.
    let mut h = Harness::new("|a");
    h.keys("qqa.<Esc>q");
    h.shared.registers_insert_for_test('q', "a.<Esc>@q");
    h.keys("@q");
    assert_eq!(h.vim.message.as_deref(), Some("Macro never ends"));
    assert_eq!(h.vim.mode, Mode::Normal);
}

#[test]
fn visual_block() {
    check("|abc\ndef\nghi", "<C-v>jld", "|c\nf\nghi");
    check("|abc\ndef\nghi", "l<C-v>jlhd", "a|c\ndf\nghi");
    check("|abc\ndef\nghi", "<C-v>jjIX<Esc>", "|Xabc\nXdef\nXghi");
    check("|ab\nc\ndef", "<C-v>jjlA!<Esc>", "ab|!\nc !\nde!f");
    check("|abc\ndef", "<C-v>jcX<Esc>", "|Xbc\nXef");
    check("|abc\ndef", "<C-v>jcX<Esc>u", "abc\n|def");
    check("|ab\ncd", "<C-v>jy$p", "ab|a\ncdc");
    check("|ab\ncd", "<C-v>jyGo<Esc>p", "ab\ncd\n|a\nc");
    check("|abc\ndef", "<C-v>jlrx", "|xxc\nxxf");
    check("|abc\ndef", "<C-v>jU", "|Abc\nDef");
    // A line the block does not reach gives it nothing.
    check("|abcd\nx\nefgh", "<C-v>jjlld", "|d\n\nh");
    check("ab|cd\nx\nefgh", "<C-v>jjIX<Esc>", "ab|Xcd\nx\nefXgh");
    check("|a\nb\nc", "<C-v>j>", "    |a\n    b\nc");

    let mut h = Harness::new("|abc\ndef");
    h.keys("<C-v>jl");
    assert_eq!(h.vim.mode, Mode::VisualBlock);
    assert_eq!(h.vim.mode.label(), "V-BLOCK");
    assert_eq!(h.vim.selections(&h.buf), [(0, 2), (4, 6)]);
    h.keys("v");
    assert_eq!(h.vim.mode, Mode::Visual);
    assert_eq!(h.vim.selections(&h.buf), [(0, 6)]);
    h.keys("<C-v><C-v>");
    assert_eq!(h.vim.mode, Mode::Normal);
    h.keys("gv");
    assert_eq!(h.vim.mode, Mode::VisualBlock);

    // The last selection follows the edits made since: after `>` the same
    // lines, as `>gv` has it, and after lines go above it, its own still.
    let mut h = Harness::new("one\n|two\nthree\nfour");
    h.keys("Vj>gv>");
    assert_eq!(h.buf.text(), "one\n        two\n        three\nfour\n");
    h.keys("<Esc>ggOzero<Esc>gvd");
    assert_eq!(h.buf.text(), "zero\none\nfour\n");
    // As well when `>gv` is what a key stands for.
    let mut h = Harness::new("one\n|two\nthree\nfour");
    h.shared
        .keymap
        .bind(MapMode::Visual, "g>", "operator.indent");
    h.shared.keymap.bind_keys(MapMode::Visual, ">", "g>gv");
    h.keys("Vj>>");
    assert_eq!(h.buf.text(), "one\n        two\n        three\nfour\n");
    assert_eq!(h.vim.mode, Mode::VisualLine);

    // In the other visual modes `I` and `A` go to the ends of the selection.
    check("a |bcd e", "veIX<Esc>", "a |Xbcd e");
    check("a |bcd e", "veAX<Esc>", "a bcd|X e");
}

#[test]
fn surround() {
    check("|foo bar", "ysiw)", "|(foo) bar");
    check("|foo bar", "ysiw(", "|( foo ) bar");
    check("|foo bar", "ysiwb", "|(foo) bar");
    check("|foo bar", "ys$\"", "|\"foo bar\"");
    check("|foo bar", "ysiw*", "|*foo* bar");
    check("  fo|o bar", "yss]", "  |[foo bar]");
    check("(fo|o)", "ds)", "|foo");
    check("( fo|o )", "ds(", "|foo");
    check("a \"fo|o\" b", "ds\"", "a |foo b");
    check("\"fo|o\"", "cs\"'", "|'foo'");
    check("(fo|o)", "cs)]", "|[foo]");
    check("(fo|o)", "cs){", "|{ foo }");
    check("f(\n  |x\n)", "cs)]", "f|[\n  x\n]");
    check("|foo bar", "veS]", "|[foo] bar");
    check("  |foo\n  bar", "VjS}", "  |{\n  foo\n  bar\n  }");
    check("|ab\ncd", "<C-v>jS)", "|(a)b\n(c)d");
    // One change: to repeat, and to undo.
    check("|a b", "ysiw)W.", "(a) |(b)");
    check("|a b", "ysiw)u", "|a b");
    // Escape gives the operator up; nothing is left waiting.
    check("|foo", "ysiw<Esc>x", "|oo");
    check("|foo", "ds<Esc>x", "|oo");
    check("fo|o", "ds)", "fo|o");
    // The operators `s` comes after are what they were.
    check("|foo bar\nx", "yyp", "foo bar\n|foo bar\nx");
    check("|foo bar", "dw", "|bar");
    check("|foo bar", "cwx<Esc>", "|x bar");

    let mut h = Harness::new("|foo");
    h.keys("ysiw");
    assert_eq!(h.vim.pending_keys().unwrap().awaiting, Some(Awaiting::Char));
    assert_eq!(h.vim.pending_display(), "ysiw");
}

fn check_pairs(before: &str, keys: &str, after: &str) {
    let mut h = Harness::new(before);
    h.shared.auto_pairs = true;
    h.keys(keys);
    assert_eq!(h.state(), after, "keys: {keys}");
}

#[test]
fn auto_pairs() {
    check_pairs("|", "i(", "(|)");
    check_pairs("|", "i()", "()|");
    check_pairs("|", "i[{\"", "[{\"|\"}]");
    check_pairs("|", "i\"x\"", "\"x\"|");
    check_pairs("|", "if(x<Esc>", "f(|x)");
    // Not in front of a word, and an apostrophe is not a quote.
    check_pairs("|foo", "i(", "(|foo");
    check_pairs("do|n", "a't", "don't|");
    check_pairs("|", "i\\\"", "\\\"|");
    // Taking the opening one back takes both.
    check_pairs("|", "i(<BS>", "|");
    check_pairs("|", "i(x<BS><BS>", "|");
    check_pairs("(|)x", "i<BS>", "|x");
    check_pairs("|", "i{<CR>", "{\n    |\n}");
    // Repeated as it was typed.
    check_pairs("|\n\n", "ifoo(x<Esc>j.", "foo(x)\nfoo(|x)");
    // Pasted text is left alone.
    let mut h = Harness::new("|");
    h.shared.auto_pairs = true;
    h.keys("i");
    let mut cx = Ctx {
        buf: &mut h.buf,
        shared: &mut h.shared,
        clipboard: &mut h.clipboard,
        viewport: Viewport {
            top: 0,
            height: 10,
            scroll_off: 0,
        },
        lang: &h.lang,
        syntax: None,
        file: None,
    };
    h.vim.paste("f(", &mut cx);
    assert_eq!(h.buf.text(), "f(\n");
    // And only what the language pairs is paired.
    let mut h = Harness::new("|");
    h.shared.auto_pairs = true;
    h.lang.pairs.retain(|pair| pair.0 != '\'');
    h.keys("i<'a");
    assert_eq!(h.state(), "<'a|");
    // Off unless asked for.
    check("|", "i(", "(|");
}

/// A stand-in for a syntax tree of a file with code of other languages
/// in it: a line with `py` in it is Python, one with `css` is CSS, which
/// has no line comments, and the others are of the file's language.
struct Languages;

impl SyntaxTree for Languages {
    fn object(&mut self, _: &Buffer, _: usize, _: char, _: bool) -> Option<(usize, usize)> {
        None
    }

    fn enclosing(&mut self, _: &Buffer, _: usize, _: usize) -> Option<(usize, usize)> {
        None
    }

    fn neighbor(&mut self, _: &Buffer, _: usize, _: char, _: bool) -> Option<usize> {
        None
    }

    fn line_comment_at(&mut self, buf: &Buffer, pos: usize) -> Option<Option<String>> {
        // Asked at the first char of a line that is not a blank.
        assert!(!matches!(buf.char_at(pos), ' ' | '\n'));
        let line = buf.line_string(buf.line_of(pos));
        if line.contains("py") {
            Some(Some("#".to_string()))
        } else if line.contains("css") {
            Some(None)
        } else {
            None
        }
    }
}

#[test]
fn comments_are_those_of_the_language_of_the_code() {
    let check = |before: &str, keys: &str, after: &str| {
        let mut h = Harness::new(before);
        h.lang.line_comment = Some("//".to_string());
        h.syntax = Some(Box::new(Languages));
        h.keys(keys);
        assert_eq!(h.state(), after, "keys: {keys}");
    };
    // Code of another language, and the file's own.
    check("|py = 1", "gcc", "|# py = 1");
    check("|# py = 1", "gcc", "|py = 1");
    check("|rs = 1", "gcc", "|// rs = 1");
    // A language with no line comments: nothing to do, and not the
    // file's comments.
    check("|css { }", "gcc", "|css { }");
    // Lines of two languages: that of the first that is not blank.
    check("|\n  py = 1\nrs = 1", "gc2j", "|\n#   py = 1\n# rs = 1");
    check("|rs = 1\npy = 1", "gcj", "|// rs = 1\n// py = 1");
    check("  py|thon\n  css", "Vjgc", "  |# python\n  # css");
    // And so when lines are broken again.
    let mut h = Harness::new("# py |aa bb cc dd\n# py ee");
    h.lang.text_width = 12;
    h.lang.line_comment = Some("//".to_string());
    h.syntax = Some(Box::new(Languages));
    h.keys("gqip");
    assert_eq!(h.state(), "# py aa bb\n# cc dd py\n|# ee");
    // With no tree, the file's.
    let mut h = Harness::new("|py = 1");
    h.lang.line_comment = Some("//".to_string());
    h.keys("gcc");
    assert_eq!(h.state(), "|// py = 1");
}

/// A stand-in for a syntax tree: a word is in a line, a line in the text,
/// and every line is a "function".
struct Lines;

impl SyntaxTree for Lines {
    fn object(
        &mut self,
        buf: &Buffer,
        pos: usize,
        kind: char,
        around: bool,
    ) -> Option<(usize, usize)> {
        let line = buf.line_of(pos);
        let (start, end) = (motion::first_non_blank(buf, line), buf.line_end(line));
        match (kind, around) {
            ('f', true) => Some((start, end)),
            ('f', false) => Some((start + 1, end - 1)),
            _ => None,
        }
    }

    fn enclosing(&mut self, buf: &Buffer, start: usize, end: usize) -> Option<(usize, usize)> {
        let line = buf.line_of(start);
        let word = motion::word_under_cursor(buf, start)?;
        let line = (buf.line_start(line), buf.line_end(line));
        let all = (0, buf.max_offset());
        [word, line, all]
            .into_iter()
            .find(|&(s, e)| s <= start && end <= e && (s, e) != (start, end))
    }

    fn neighbor(&mut self, buf: &Buffer, pos: usize, kind: char, forward: bool) -> Option<usize> {
        let line = buf.line_of(pos);
        match (kind, forward) {
            ('f', true) if line < buf.last_line() => Some(buf.line_start(line + 1)),
            ('f', false) if line > 0 => Some(buf.line_start(line - 1)),
            _ => None,
        }
    }
}

fn with_syntax(text: &str) -> Harness {
    let mut h = Harness::new(text);
    h.syntax = Some(Box::new(Lines));
    h
}

#[test]
fn syntax_objects_and_motions() {
    let mut h = with_syntax("a\n  [f|oo]\nb");
    h.keys("dif");
    assert_eq!(h.state(), "a\n  [|]\nb");
    // A whole one that has its lines to itself goes with them.
    let mut h = with_syntax("a\n  [f|oo]\nb");
    h.keys("daf");
    assert_eq!(h.state(), "a\n|b");
    let mut h = with_syntax("a\n  [f|oo]\nb");
    h.keys("vaf");
    assert_eq!(h.vim.selection(&h.buf), Some((2, 9)));

    let mut h = with_syntax("|a\nb\nc");
    h.keys("2]f");
    assert_eq!(h.state(), "a\nb\n|c");
    h.keys("[f");
    assert_eq!(h.state(), "a\n|b\nc");
    h.keys("d]f");
    assert_eq!(h.state(), "a\n|\nc");
    // `''` goes back over one of these jumps.
    h.keys("gg]f''");
    assert_eq!(h.state(), "|a\n\nc");

    // With no syntax tree they do nothing, and leave nothing pending.
    check("|foo(a)", "difx", "|oo(a)");
    check("|a\nb", "]fx", "|\nb");
}

#[test]
fn expands_and_shrinks_the_selection() {
    let mut h = with_syntax("foo b|ar baz\nqux");
    h.keys("]x");
    assert_eq!(h.vim.mode, Mode::Visual);
    assert_eq!(h.vim.selection(&h.buf), Some((4, 7)));
    h.keys("]x");
    assert_eq!(h.vim.selection(&h.buf), Some((0, 11)));
    h.keys("]x");
    assert_eq!(h.vim.selection(&h.buf), Some((0, 15)));
    h.keys("[x");
    assert_eq!(h.vim.selection(&h.buf), Some((0, 11)));
    h.keys("[x[x");
    assert_eq!(h.vim.mode, Mode::Normal);
    assert_eq!(h.state(), "foo b|ar baz\nqux");
    // A selection moved by hand has no steps back.
    h.keys("]xl[x");
    assert_eq!(h.vim.mode, Mode::Visual);
    assert_eq!(h.vim.selection(&h.buf), Some((4, 8)));

    let mut h = Harness::new("|foo");
    h.keys("]x");
    assert_eq!(h.vim.mode, Mode::Normal);
    assert_eq!(
        h.vim.message.as_deref(),
        Some("No syntax tree for this file")
    );
}

/// What flash does, on the keys med gives it: `s`, and `z` after an
/// operator, to go to text; `S` for a syntax node; `r` after an operator
/// for it to work elsewhere; and `f` `F` `t` `T` on every line on screen.
fn bind_flash(h: &mut Harness) {
    let keymap = &mut h.shared.keymap;
    for mode in [MapMode::Normal, MapMode::Visual] {
        keymap.bind(mode, "s", "motion.flash");
    }
    keymap.bind(MapMode::Operator, "z", "motion.flash");
    keymap.bind(MapMode::Operator, "r", "motion.flash_remote");
    for mode in [MapMode::Normal, MapMode::Operator] {
        keymap.bind(mode, "S", "select.flash");
    }
    for mode in [MapMode::Normal, MapMode::Visual, MapMode::Operator] {
        keymap.bind(mode, "f", "motion.flash_find_forward");
        keymap.bind(mode, "F", "motion.flash_find_backward");
        keymap.bind(mode, "t", "motion.flash_till_forward");
        keymap.bind(mode, "T", "motion.flash_till_backward");
    }
}

fn flash_harness(text: &str) -> Harness {
    let mut h = Harness::new(text);
    bind_flash(&mut h);
    h
}

fn flash_labels(h: &Harness) -> Vec<(usize, Option<char>)> {
    let found = h.vim.flash().expect("flash is looking for text");
    found.matches.iter().map(|m| (m.start, m.label)).collect()
}

#[test]
fn flash_goes_to_a_label() {
    let mut h = flash_harness("|one two\nthree two\n");
    h.keys("s");
    assert_eq!(flash_labels(&h), []);
    assert_eq!(
        h.vim.pending_keys().and_then(|pending| pending.awaiting),
        Some(Awaiting::Flash)
    );
    // The nearest first; `w` and `h` come after a `t`, so are no labels.
    h.keys("t");
    assert_eq!(
        flash_labels(&h),
        [(4, Some('a')), (8, Some('s')), (14, Some('d'))]
    );
    // A place keeps its label as the text gets longer.
    h.keys("w");
    assert_eq!(flash_labels(&h), [(4, Some('a')), (14, Some('d'))]);
    assert_eq!(h.vim.pending_display(), "stw");
    assert_eq!(h.state(), "|one two\nthree two");

    h.keys("d");
    assert_eq!(h.state(), "one two\nthree |two");
    assert!(h.vim.flash().is_none());
    assert!(!h.vim.has_pending());
    // A jump, to come back from.
    assert_eq!(h.effects, [Effect::Jump { from: 0 }]);
    assert_eq!(h.keys("``").state(), "|one two\nthree two");
}

#[test]
fn flash_keys_that_are_not_text() {
    // Enter: the first place after the cursor.
    let mut h = flash_harness("one |two\nthree two\n");
    assert_eq!(h.keys("stw<CR>").state(), "one two\nthree |two");
    // And around to the first there is.
    assert_eq!(h.keys("son<CR>").state(), "|one two\nthree two");

    // Backspace takes a character back, and with none left gives up.
    h.keys("stw<BS>");
    assert_eq!(h.vim.pending_display(), "st");
    assert_eq!(flash_labels(&h).len(), 3);
    h.keys("<BS>");
    assert_eq!(h.vim.pending_display(), "s");
    assert_eq!(flash_labels(&h), []);
    h.keys("<BS>");
    assert!(!h.vim.has_pending());
    assert_eq!(h.state(), "|one two\nthree two");

    // Escape gives up, and leaves a selection as it was.
    h.keys("vstw<Esc>");
    assert!(!h.vim.has_pending());
    assert_eq!(h.vim.mode, Mode::Visual);
    assert_eq!(h.keys("<Esc>").state(), "|one two\nthree two");

    // Text that is nowhere on screen gives up as well.
    h.keys("stq");
    assert!(!h.vim.has_pending());
    assert_eq!(h.vim.message.as_deref(), Some("Pattern not found: tq"));
    assert_eq!(h.state(), "|one two\nthree two");
    // A digit is text like any other, not a count.
    let mut h = flash_harness("|a1 b2 c2\n");
    h.keys("s2");
    assert_eq!(flash_labels(&h), [(4, Some('a')), (7, Some('s'))]);
    assert_eq!(h.keys("s").state(), "a1 b2 c|2");
}

#[test]
fn flash_is_a_motion() {
    // After an operator, up to and with the first character found.
    let mut h = flash_harness("|one two three\n");
    h.keys("dzth");
    assert_eq!(flash_labels(&h), [(8, Some('s'))]);
    assert_eq!(h.keys("s").state(), "|hree");
    // Backwards too.
    let mut h = flash_harness("one two |three\n");
    assert_eq!(h.keys("dzons").state(), "|hree");
    // Nothing is done when it gives up.
    let mut h = flash_harness("|one two three\n");
    assert_eq!(h.keys("dzth<Esc>").state(), "|one two three");
    assert!(!h.vim.has_pending());

    // In visual mode the selection goes there.
    let mut h = flash_harness("|one two three\n");
    h.keys("vsths");
    assert_eq!(h.vim.mode, Mode::Visual);
    assert_eq!(h.vim.selection(&h.buf), Some((0, 9)));
    assert_eq!(h.keys("d").state(), "|hree");

    // Unbound, `s` is vim's own.
    check("|abc", "sx<esc>", "|xbc");
}

#[test]
fn finds_on_every_line_on_screen() {
    let mut h = flash_harness("|ab xb\ncb db\n");
    assert_eq!(h.keys("fb").state(), "a|b xb\ncb db");
    assert!(!h.vim.has_pending());
    // Where it could go next is marked, and the text it looked through
    // from here on is what a host dims.
    let view = h.vim.flash().expect("the find left its marks");
    assert_eq!(flash_labels(&h), [(4, None), (7, None), (10, None)]);
    assert_eq!((view.dim, view.nodes), ((2, 11), false));

    // Its key again goes on, onto the next line; the key that looks the
    // other way goes back.
    assert_eq!(h.keys("f").state(), "ab x|b\ncb db");
    assert_eq!(h.keys("f").state(), "ab xb\nc|b db");
    assert_eq!(flash_labels(&h), [(10, None)]);
    assert_eq!(h.keys("F").state(), "ab x|b\ncb db");
    assert_eq!(flash_labels(&h), [(7, None), (10, None)]);
    // `;` and `,` do the same, and a count is how many to go on by.
    assert_eq!(h.keys(";").state(), "ab xb\nc|b db");
    assert_eq!(h.keys(",").state(), "ab x|b\ncb db");
    assert_eq!(h.keys("2f").state(), "ab xb\ncb d|b");
    // Any other key and the marks are gone: `f` is a new find again.
    h.keys("h");
    assert!(h.vim.flash().is_none());
    h.keys("f");
    assert!(h.vim.has_pending());
    assert_eq!(h.keys("b").state(), "ab xb\ncb d|b");
    assert_eq!(flash_labels(&h), []);

    // Backwards the key goes on backwards, and the other one forwards.
    let mut h = flash_harness("ab xb\ncb |db\n");
    assert_eq!(h.keys("Fb").state(), "ab xb\nc|b db");
    assert_eq!(flash_labels(&h), [(1, None), (4, None)]);
    assert_eq!(h.vim.flash().map(|view| view.dim), Some((0, 7)));
    assert_eq!(h.keys("f").state(), "ab x|b\ncb db");
    assert_eq!(h.keys("F").state(), "ab xb\nc|b db");

    // `t` stops short, and goes on past the one it is next to.
    let mut h = flash_harness("|ab xb\ncb db\n");
    assert_eq!(h.keys("tb").state(), "|ab xb\ncb db");
    assert_eq!(h.keys("t").state(), "ab |xb\ncb db");
    assert_eq!(h.keys("t").state(), "ab xb\n|cb db");
    // Another find's key is a new find.
    h.keys("f");
    assert!(h.vim.has_pending());
    assert_eq!(h.keys("d").state(), "ab xb\ncb |db");

    // After an operator it is done with, and leaves nothing marked.
    let mut h = flash_harness("|ab\ncd ef\n");
    assert_eq!(h.keys("dfd").state(), "| ef");
    assert!(h.vim.flash().is_none());
    // In visual mode the selection goes along.
    let mut h = flash_harness("|ab\ncd ef\n");
    h.keys("vfdf");
    assert_eq!(h.vim.selection(&h.buf), Some((0, 5)));
    let mut h = flash_harness("|ab\ncd ed\n");
    h.keys("vfdf");
    assert_eq!(h.vim.selection(&h.buf), Some((0, 8)));

    // Unbound, `f` stays on its line.
    check("|ab\ncd", "fd", "|ab\ncd");
}

#[test]
fn selects_a_syntax_node_by_its_label() {
    let mut h = with_syntax("foo b|ar baz\nqux");
    bind_flash(&mut h);
    h.keys("S");
    // The nodes around the cursor, from the smallest out: nothing is
    // dimmed, and the labels go beside the nodes.
    let view = h.vim.flash().expect("the nodes are labelled");
    assert_eq!((view.dim, view.nodes), ((0, 0), true));
    let nodes: Vec<_> = view
        .matches
        .iter()
        .map(|m| (m.start, m.end, m.label))
        .collect();
    assert_eq!(
        nodes,
        [(4, 7, Some('a')), (0, 11, Some('s')), (0, 15, Some('d'))]
    );
    assert_eq!(h.vim.pending_display(), "S");

    h.keys("s");
    assert_eq!(h.vim.mode, Mode::Visual);
    assert_eq!(h.vim.selection(&h.buf), Some((0, 11)));
    assert!(h.vim.flash().is_none());
    // A step like `]x`'s: `[x` leads back from it, `]x` further out.
    h.keys("]x");
    assert_eq!(h.vim.selection(&h.buf), Some((0, 15)));
    h.keys("[x[x");
    assert_eq!(h.vim.mode, Mode::Normal);
    assert_eq!(h.state(), "foo b|ar baz\nqux");

    // Enter is the smallest; a key that is no label gives up.
    h.keys("S<CR>");
    assert_eq!(h.vim.selection(&h.buf), Some((4, 7)));
    h.keys("<Esc>Sx");
    assert!(!h.vim.has_pending());
    assert_eq!(h.vim.mode, Mode::Normal);

    // After an operator, the node is what it acts on.
    assert_eq!(h.keys("bdSa").state(), "foo | baz\nqux");
    // On the blank the smallest is the line.
    assert_eq!(h.keys("dSa").state(), "|\nqux");

    let mut h = flash_harness("|foo");
    h.keys("S");
    assert!(!h.vim.has_pending());
    assert_eq!(
        h.vim.message.as_deref(),
        Some("No syntax tree for this file")
    );
}

#[test]
fn an_operator_works_elsewhere_and_comes_back() {
    // `yr`, the place, and there the motion: the cursor ends where it was.
    let mut h = flash_harness("o|ne two\nthree four\n");
    h.keys("yrf");
    assert_eq!(flash_labels(&h), [(14, Some('a'))]);
    h.keys("a");
    assert_eq!(h.state(), "one two\nthree |four");
    assert_eq!(
        h.vim.pending_keys().map(|pending| pending.mode),
        Some(MapMode::Operator)
    );
    h.keys("iw");
    assert_eq!(h.state(), "o|ne two\nthree four");
    assert_eq!(h.clipboard.0.as_deref(), Some("four"));
    assert!(!h.vim.has_pending());

    // Where it was moves with the text taken away before it.
    let mut h = flash_harness("one two\nthree fo|ur\n");
    assert_eq!(h.keys("drtsiw").state(), "one \nthree fo|ur");
    // A change comes back when the typing is done.
    let mut h = flash_harness("o|ne two\nthree four\n");
    h.keys("crfaiwx");
    assert_eq!(h.state(), "one two\nthree x|");
    assert_eq!(h.keys("<Esc>").state(), "o|ne two\nthree x");
    // Given up on, there or before, it comes back as well.
    assert_eq!(h.keys("yrta<Esc>").state(), "o|ne two\nthree x");
    assert_eq!(h.keys("yrt<Esc>").state(), "o|ne two\nthree x");
    assert!(!h.vim.has_pending());
    // The node there, with `S`.
    let mut h = with_syntax("o|ne two\nthree four\n");
    bind_flash(&mut h);
    assert_eq!(h.keys("drfaSa").state(), "o|ne two\nthree ");
}

#[test]
fn insert_puts_a_register_in() {
    check("|foo bar", "yiwA <C-r>0<Esc>", "foo bar fo|o");
    check("|foo bar", "\"ayiwwi<C-r>a <Esc>", "foo foo| bar");
    // Whole lines come with their line break.
    check("|ab\ncd", "yyjA<C-r>0<Esc>", "ab\ncdab\n|");
    // One step to undo, with what was typed around it.
    check("|foo bar", "yiw$A <C-r>0!<Esc>u", "foo ba|r");
    // `.` puts in the text of then, not what the register holds now.
    check("|foo bar", "yiwA<C-r>0<Esc>0wyiw$.", "foo barfoofo|o");
    // A macro reads the register again.
    check("|ab cd", "yiwqqA<C-r>0<Esc>q0wyiw@q", "ab cdabcda|b");

    let mut h = Harness::new("|a");
    h.keys("i<C-r>");
    let pending = h.vim.pending_keys().expect("it waits for a name");
    assert_eq!(pending.awaiting, Some(Awaiting::Register));
    h.keys("z");
    assert_eq!(h.vim.message.as_deref(), Some("Nothing in register z"));
    assert_eq!(h.vim.mode, Mode::Insert);
    assert!(!h.vim.has_pending());
    // Another key than a name gives up, and is not typed.
    assert_eq!(h.keys("<C-r><Esc>x").state(), "x|a");
    assert_eq!(h.vim.mode, Mode::Insert);
}

#[test]
fn insert_runs_one_normal_command() {
    check("ab |cd ef", "i<C-o>dwX<Esc>", "ab |Xef");
    // The command and the typing are one step to undo, and one to repeat.
    check("ab |cd ef", "i<C-o>dwX<Esc>u", "ab |cd ef");
    check("|a b c d", "i<C-o>dwX<Esc>.", "|Xc d");
    // A count and an operator are still one command.
    check("|abcdef", "i<C-o>2x-<Esc>", "|-cdef");
    check("|a b c d", "i<C-o>d2w-<Esc>", "|-c d");
    // One that inserts goes on with the insert.
    check("|ab", "ix<C-o>Ay<Esc>u", "|ab");
    check("|ab", "ix<C-o>Ay<Esc>", "xab|y");

    let mut h = Harness::new("a|b");
    // The cursor stays after the end of the line.
    assert_eq!(h.keys("a<C-o>").state(), "ab|");
    assert_eq!(h.vim.mode, Mode::Normal);
    // Given up on, it is insert mode again.
    h.keys("<Esc>");
    assert_eq!(h.vim.mode, Mode::Insert);
    h.keys("<C-o>d");
    assert_eq!(h.vim.mode, Mode::Normal);
    h.keys("b");
    assert_eq!(h.vim.mode, Mode::Insert);
    assert_eq!(h.keys("<Esc>").state(), "|");

    // A command that goes to another mode stays there: the insert is over.
    let mut h = Harness::new("|ab cd");
    h.keys("ix<C-o>v");
    assert_eq!(h.vim.mode, Mode::Visual);
    assert_eq!(h.keys("ed").state(), "x| cd");
    assert_eq!(h.vim.mode, Mode::Normal);
    assert_eq!(h.keys("u").state(), "xa|b cd");
    assert_eq!(h.keys("u").state(), "|ab cd");
    let mut h = Harness::new("|ab");
    h.keys("ix<C-o>:");
    assert_eq!(h.vim.mode, Mode::Command);
    h.keys("<Esc>");
    assert_eq!(h.vim.mode, Mode::Normal);
    assert_eq!(h.keys("u").state(), "|ab");
}

#[test]
fn insert_puts_a_key_in_as_it_is() {
    check("|x", "i<Tab><Esc>", "   | x");
    check("|x", "i<C-v><Tab><Esc>", "|\tx");
    check("  |", "A<C-v><CR>x<Esc>", "  \n|x");
    check("|x", "i<C-v><Tab><Esc>.", "|\t\tx");
    let mut h = Harness::new("|");
    h.shared.auto_pairs = true;
    assert_eq!(h.keys("i(").state(), "(|)");
    assert_eq!(h.keys("<C-v>(").state(), "((|)");
    h.keys("<C-v>");
    let pending = h.vim.pending_keys().expect("it waits for a key");
    assert_eq!(pending.awaiting, Some(Awaiting::Char));
    // A key that is not text gives up.
    assert_eq!(h.keys("<Esc>").state(), "((|)");
    assert_eq!(h.vim.mode, Mode::Insert);
}

#[test]
fn the_command_line_puts_a_register_in() {
    let mut h = Harness::new("|foo bar\nbaz");
    h.keys("yiw:s/<C-r>0/x");
    assert_eq!(h.vim.cmdline(), Some((':', "s/foo/x")));
    // In the middle of the line.
    h.keys("<Left><Left><C-r>0");
    assert_eq!(h.vim.cmdline(), Some((':', "s/foofoo/x")));
    assert_eq!(h.vim.cmdline_cursor(), Some(8));
    // Any other key gives up, and the line stays open.
    h.keys("<C-r><Esc>");
    assert_eq!(h.vim.cmdline(), Some((':', "s/foofoo/x")));
    h.keys("<Esc>");
    // Of more lines, the first.
    h.keys("yj:<C-r>0");
    assert_eq!(h.vim.cmdline(), Some((':', "foo bar")));
    h.keys("<Esc>");
    // The word under the cursor.
    h.keys("w/<C-r><C-w>");
    assert_eq!(h.vim.cmdline(), Some(('/', "bar")));
    h.keys("<Esc>:<C-r>/");
    assert_eq!(h.vim.cmdline(), Some((':', "")));
    h.keys("<Esc>");
    check("|ab cd\nab", "/<C-r><C-w><CR>", "ab cd\n|ab");
}

#[test]
fn deleted_text_goes_to_the_numbered_registers() {
    let text = |h: &Harness, name: char| h.shared.register(name).map(|r| r.text.clone());
    let mut h = Harness::new("|a\nb\nc\nd e\nf");
    h.keys("dddddd");
    assert_eq!(text(&h, '1').as_deref(), Some("c\n"));
    assert_eq!(text(&h, '2').as_deref(), Some("b\n"));
    assert_eq!(text(&h, '3').as_deref(), Some("a\n"));
    assert_eq!(text(&h, '-'), None);
    // Less than a line: `"-`, and the numbered ones stay.
    assert_eq!(h.keys("dw").state(), "|e\nf");
    assert_eq!(text(&h, '-').as_deref(), Some("d "));
    assert_eq!(text(&h, '1').as_deref(), Some("c\n"));
    assert_eq!(h.keys("x").state(), "|\nf");
    assert_eq!(text(&h, '-').as_deref(), Some("e"));
    // Into a register asked for by name: that one only.
    h.keys("\"add");
    assert_eq!(text(&h, 'a').as_deref(), Some("\n"));
    assert_eq!(text(&h, '1').as_deref(), Some("c\n"));
    assert_eq!(text(&h, '-').as_deref(), Some("e"));
    // A yank is none of these.
    h.keys("yy");
    assert_eq!(text(&h, '0').as_deref(), Some("f\n"));
    assert_eq!(text(&h, '1').as_deref(), Some("c\n"));
    // They are put by name.
    assert_eq!(h.keys("\"3p").state(), "f\n|a");
    assert_eq!(h.keys("\"-P").state(), "f\n|ea");

    // More lines than one, and what a jump's motion takes: `"1`.
    let mut h = Harness::new("a|b\ncd\n(x) y");
    h.keys("vjd");
    assert_eq!(text(&h, '1').as_deref(), Some("b\ncd"));
    h.keys("jd%");
    assert_eq!(text(&h, '1').as_deref(), Some("(x)"));
    assert_eq!(text(&h, '2').as_deref(), Some("b\ncd"));
    assert_eq!(text(&h, '-'), None);
    // A change stores as a delete does.
    assert_eq!(h.keys("wcwz<Esc>").state(), "a\n |z");
    assert_eq!(text(&h, '-').as_deref(), Some("y"));
    assert_eq!(h.keys("cc<Esc>").state(), "a\n|");
    assert_eq!(text(&h, '1').as_deref(), Some(" z\n"));

    // The ninth is the last: the oldest is gone.
    let mut h = Harness::new("|0\n1\n2\n3\n4\n5\n6\n7\n8\n9\nx");
    h.keys("dddddddddddddddddddd");
    assert_eq!(text(&h, '1').as_deref(), Some("9\n"));
    assert_eq!(text(&h, '9').as_deref(), Some("1\n"));
}

#[test]
fn some_registers_only_give_text() {
    // What was last typed in insert mode.
    check("|x", "ihello<Esc>\".p", "hellohell|ox");
    check("|x", "ihello<Esc>o<C-r>.<Esc>", "hellox\nhell|o");
    // Keys that go back end what was typed: it is what came after.
    check("|x", "iab<Left>cd<Esc>$\".p", "acdbxc|d");
    check("|x", "iabc<BS><BS><BS><BS>de<Esc>$\".p", "dexd|e");
    // The last ex line, the last search.
    check("|a b", ":noh<CR>\":p", "ano|h b");
    check("|a b", "/b<CR>\"/P", "a |bb");
    let mut h = Harness::new("|a");
    h.keys("\"%p");
    assert_eq!(h.state(), "|a");
    h.file = Some("src/main.rs".to_string());
    assert_eq!(h.keys("\"%p").state(), "asrc/main.r|s");
    assert_eq!(h.keys("o<C-r>%<Esc>").state(), "asrc/main.rs\nsrc/main.r|s");

    // Nothing can be put in them.
    let mut h = Harness::new("|ab\ncd");
    h.keys("\"%yy");
    assert_eq!(
        h.vim.message.as_deref(),
        Some("Register % cannot be written")
    );
    assert_eq!(h.keys("\".dd").state(), "|ab\ncd");
    assert_eq!(h.keys("\":x").state(), "|ab\ncd");
    assert_eq!(h.keys("v\"/d").state(), "|ab\ncd");
    assert!(h.vim.message.is_some());
    // The register asked for is not kept for the next command.
    assert_eq!(h.keys("<Esc>dd").state(), "|cd");

    // Every register with text in it, for `:registers`.
    let mut h = Harness::new("|ab\ncd");
    h.file = Some("a.txt".to_string());
    h.keys("\"qyiwddix<Esc>:noh<CR>");
    let listed = h
        .shared
        .registers(&mut h.clipboard, h.file.as_deref())
        .into_iter()
        .map(|(name, register)| (name, register.text))
        .collect::<Vec<_>>();
    let expected = [
        ('"', "ab\n"),
        ('0', "ab"),
        ('1', "ab\n"),
        ('q', "ab"),
        ('.', "x"),
        (':', "noh"),
        ('%', "a.txt"),
    ];
    let expected = expected.map(|(name, text)| (name, text.to_string()));
    assert_eq!(listed, expected);
}

#[test]
fn marks_of_the_last_change() {
    // What was put, and what was yanked.
    let mut h = Harness::new("|foo bar");
    h.keys("yiw$p");
    assert_eq!((h.vim.mark('['), h.vim.mark(']')), (Some(7), Some(9)));
    assert_eq!(h.keys("0`]").state(), "foo barfo|o");
    assert_eq!(h.keys("`[").state(), "foo bar|foo");
    check("foo |bar baz", "yiw$`[", "foo |bar baz");
    check("foo |bar baz", "yiw$`]", "foo ba|r baz");
    check("|a\nb\nc", "jyyggjp'[", "a\nb\n|b\nc");
    check("|a\nb\nc", "yjG'[", "|a\nb\nc");
    check("|a\nb\nc", "yjG']", "a\n|b\nc");
    // What was typed, from its first character to its last.
    let mut h = Harness::new("|x");
    h.keys("ifoo<Esc>");
    let marks = ['[', ']', '.'].map(|name| h.vim.mark(name));
    assert_eq!(marks, [Some(0), Some(2), Some(2)]);
    // They can be set.
    check("|ab cd ef", "wm[wm]0`[", "ab |cd ef");
    check("|ab cd ef", "wm[wm]0d`]", "|ef");
    // Where the last change was.
    check("|aa\nbb\ncc", "jlxgg`.", "aa\n|b\ncc");
    check("|aa\nbb\ncc", "jlxGOnew<Esc>gg'.", "aa\nb\n|new\ncc");
    check("|aa\nbb", "jlrxggOnew<Esc>gg`.", "ne|w\naa\nbx");
    // An undo is not a change to mark: the mark stays with what was undone.
    check("|aa\nbb\ncc", "xjjxugg`.", "a\nbb\nc|c");
    // `.` and `^` are not for `m` to set.
    check("|aa\nbb", "xjm.gg`.", "|a\nbb");

    // The ends of the last selection.
    check("|ab cd ef", "wve<Esc>0iX<Esc>`<", "Xab |cd ef");
    check("|ab cd ef", "wve<Esc>0iX<Esc>`>", "Xab c|d ef");
    check("|ab cd ef", "wve<Esc>0m<$gvd", "| ef");
    check("|ab cd ef", "wve<Esc>$m>gvd", "ab| ");
    check("|ab cd ef", "$m>0wm<gvd", "ab| ");
}

#[test]
fn insert_again_where_it_was_left() {
    check("|ab\ncd", "afoo<Esc>jgiX<Esc>", "afoo|Xb\ncd");
    // The place moves with the text.
    check("|ab\ncd", "afoo<Esc>yyPGgiX<Esc>", "afoob\nafoo|Xb\ncd");
    check("|ab\ncd", "afoo<Esc>0xjgiX<Esc>", "foo|Xb\ncd");
    // With no insert before, where the cursor is.
    check("a|b", "giX<Esc>", "a|Xb");
    check("|ab", "A!<Esc>0gi?<Esc>.", "ab!?|?");
}

#[test]
fn through_the_places_that_changed() {
    let mut h = Harness::new("|a1\nb1\nc1\nd1");
    let line = |h: &Harness| h.buf.line_of(h.vim.cursor);
    h.keys("g;");
    assert_eq!(h.vim.message.as_deref(), Some("No change to go to"));
    // Line 0, line 1 twice, line 3.
    h.keys("xjxxjjx");
    assert_eq!(h.state(), "1\n\nc1\n|1");
    h.keys("gg");
    let mut at = Vec::new();
    for _ in 0..3 {
        h.keys("g;");
        at.push(line(&h));
    }
    // Two changes on one line are one place.
    assert_eq!(at, [3, 1, 0]);
    h.keys("g;");
    assert_eq!(h.vim.message.as_deref(), Some("At the oldest change"));
    assert_eq!(line(&h), 0);
    h.keys("g,");
    assert_eq!(line(&h), 1);
    h.keys("g,g,");
    assert_eq!(h.vim.message.as_deref(), Some("At the newest change"));
    assert_eq!(line(&h), 3);
    // A jump: `''` goes back.
    h.keys("2g;");
    assert_eq!(line(&h), 0);
    h.keys("''");
    assert_eq!(line(&h), 3);
    // The places move with the text, and a new change is the newest.
    h.keys("ggOnew<Esc>Gg;");
    assert_eq!(line(&h), 0);
    h.keys("g;");
    assert_eq!(line(&h), 4);
    h.keys("g;");
    assert_eq!(line(&h), 2);
    // An insert is a place.
    let mut h = Harness::new("|a\nb\nc\nd");
    h.keys("xjjifoo<Esc>ggg;");
    assert_eq!(h.state(), "\nb\nfo|oc\nd");
    // An undo is not: the place of what was undone is the newest still.
    let mut h = Harness::new("|a\nb\nc\nd");
    h.keys("xjjxjxuuggg;");
    assert_eq!(line(&h), 3);
    // After an operator it is a motion.
    check("|a\nb\nc\nd", "xGdg;", "|\nd");
}

#[test]
fn replace_mode_types_over_the_text() {
    check("|abcdef", "Rxy<Esc>", "x|ycdef");
    // At the end of the line, what is typed is added.
    check("a|b", "Rxyz<Esc>", "axy|z");
    // Backspace puts back what was there, and takes away what was added.
    check("|abcdef", "Rxyz<BS><BS><Esc>", "|xbcdef");
    check("a|b", "Rxyz<BS><Esc>", "ax|y");
    // Before where the typing began it only goes left.
    check("ab|cdef", "Rx<BS><BS><Esc>", "|abcdef");
    check("ab|cdef", "Rx<BS><BS>y<Esc>", "a|ycdef");
    // A line break is put in, and taken out again.
    check("|abcd", "Rx<CR>y<Esc>", "x\n|ycd");
    check("  |abcd", "Rx<CR>y<Esc>", "  x\n  |ycd");
    check("|abcd", "Rx<CR><BS><Esc>", "|xbcd");
    // With a count, what was typed goes over the text that many times.
    check("|1234567890", "3Rab<Esc>", "ababa|b7890");
    check("|12", "3Rab<Esc>", "ababa|b");
    // One change to repeat, one step to undo.
    check("|abcdef", "Rxy<Esc>l.", "xyx|yef");
    check("|abcdef", "2Rx<Esc>l.", "xxx|xef");
    check("|abcdef", "Rxyz<Esc>u", "|abcdef");
    // A character for a character, whatever their widths.
    check("|abc", "R你<Esc>", "|你bc");
    check("|你好", "Ra<Esc>", "|a好");
    check("|\tb", "Rx<Esc>", "|xb");
    // The tab key: its blanks over one character.
    check("|abcdef", "R<Tab><Esc>", "   | bcdef");
    check("|abcdef", "R<Tab><BS><Esc>", "|abcdef");
    // Back over a word, or the line: what was there comes back.
    check("|abc def", "Rxy z<C-w><Esc>", "xy|  def");
    check("|abc def", "Rxy z<C-u><Esc>", "|abc def");
    // The other keys of insert mode.
    check("|ab cdef", "yiwwR<C-r>0<Esc>", "ab a|bef");
    check("|abcdef", "Rx<C-v><Tab><Esc>", "x|\tcdef");
    check("|abcdef", "Rx<Right>y<Esc>", "xb|ydef");
    check("|abcdef", "Rx<Right>y<BS><BS><Esc>", "|xbcdef");
    // What was typed is the register `.`.
    check("|abcdef", "Rxy<Esc>$\".p", "xycdefx|y");
    check("|abcdef", "Rxy<Esc>gix<Esc>", "xy|xcdef");

    let mut h = Harness::new("|abcdef");
    h.keys("R");
    assert_eq!(h.vim.mode, Mode::Replace);
    assert_eq!(h.vim.mode.label(), "REPLACE");
    // Its keys are those of insert mode.
    h.shared.keymap.bind(MapMode::Insert, "jk", "insert.escape");
    h.keys("xjk");
    assert_eq!(h.vim.mode, Mode::Normal);
    assert_eq!(h.state(), "|xbcdef");
    // One normal mode command, and replace mode again.
    h.keys("R<C-o>");
    assert_eq!(h.vim.mode, Mode::Normal);
    h.keys("$");
    assert_eq!(h.vim.mode, Mode::Replace);
    assert_eq!(h.keys("yz<Esc>").state(), "xbcdey|z");
    // Nothing is closed for what is typed.
    let mut h = Harness::new("|abc");
    h.shared.auto_pairs = true;
    assert_eq!(h.keys("R(<Esc>").state(), "|(bc");

    // Text from the input method and pasted text go over the text too.
    let mut h = Harness::new("|abcdef\ngh");
    h.keys("R");
    let mut cx = Ctx {
        buf: &mut h.buf,
        shared: &mut h.shared,
        clipboard: &mut h.clipboard,
        viewport: Viewport {
            top: 0,
            height: 10,
            scroll_off: 0,
        },
        lang: &h.lang,
        syntax: None,
        file: None,
    };
    h.vim.type_text("你好", &mut cx);
    h.vim.paste("12\n3", &mut cx);
    h.keys("<Esc>");
    assert_eq!(h.state(), "你好12\n|3f\ngh");
    assert_eq!(h.keys("u").state(), "|abcdef\ngh");
}

#[test]
fn numbers_go_up_and_down() {
    check("x = |9", "<C-a>", "x = 1|0");
    // The cursor can be before the number, or on its last digit.
    check("|x = 9", "<C-a>", "x = 1|0");
    check("x = 1|9 y", "<C-a>", "x = 2|0 y");
    check("|-1", "<C-a>", "|0");
    check("foo-|1", "<C-a>", "foo-|2");
    check("|0xff", "<C-a>", "0x10|0");
    check("|0x0F", "<C-a>", "0x1|0");
    check("|007", "<C-a>", "00|8");
    check("|0b011", "<C-a>", "0b10|0");
    check("|5", "5<C-a>", "1|0");
    check("|10", "<C-x>", "|9");
    check("|0", "<C-x>", "-|1");
    check("a |7 b", "3<C-x>", "a |4 b");
    // No number on the line from the cursor on: nothing.
    check("a|bc", "<C-a>", "a|bc");
    check("1 a|b\n2", "<C-a>", "1 a|b\n2");
    check("|1", "<C-a>..", "|4");
    check("|1", "5<C-a>.", "1|1");
    check("|9", "<C-a>u", "|9");

    // Selected: the first number of each line's part.
    check("|1\n2\nx\n3", "VG<C-a>", "|2\n3\nx\n4");
    check("1 |2 3\n4 5", "vj<C-a>", "1 |3 3\n5 5");
    check("1 |1 1\n1 1 1", "<C-v>j<C-a>", "1 |2 1\n1 2 1");
    check("|9 9\n9", "Vj3<C-x>", "|6 9\n6");
    // One count more on each line that has a number.
    check("|0\n0\nx\n0", "VGg<C-a>", "|1\n2\nx\n3");
    check("|0\n0\nx\n0", "VG2g<C-a>", "|2\n4\nx\n6");
    check("|9\n9", "Vjg<C-x>", "|8\n7");
    // Undone, the cursor is where it was in the selection.
    check("|1\n2", "Vj<C-a>u", "1\n|2");
}

#[test]
fn the_next_match_is_selected_or_acted_on() {
    // `cgn`, then `.` for each of the others.
    check(
        "|a foo b foo c foo",
        "/foo<CR>ggcgnX<Esc>..",
        "a X b X c |X",
    );
    check("|a foo b", "/foo<CR>0dgn", "a | b");
    // The match the cursor is in, at its start, its middle or its end.
    check("|a foo b foo", "/foo<CR>0lldgn", "a | b foo");
    check("|a foo b foo", "/foo<CR>0llldgn", "a | b foo");
    check("|a foo b foo", "/foo<CR>04ldgn", "a | b foo");
    check("|a foo b foo", "/foo<CR>05ldgn", "a foo b| ");
    // After the last one, the first.
    check("|a foo b", "/foo<CR>$dgn", "a | b");
    // Backward.
    check("|a foo b foo x", "/foo<CR>$dgN", "a foo b | x");
    check("|a foo b foo x", "/foo<CR>0dgN", "a foo b | x");

    // With no operator it is selected.
    let mut h = Harness::new("|a foo b foo x");
    h.keys("gn");
    assert_eq!(h.vim.mode, Mode::Normal);
    h.keys("/foo<CR>0gn");
    assert_eq!(h.vim.mode, Mode::Visual);
    assert_eq!(h.vim.selection(&h.buf), Some((2, 5)));
    assert_eq!((h.vim.anchor, h.vim.cursor), (2, 4));
    // Again: on to the end of the next.
    h.keys("gn");
    assert_eq!(h.vim.selection(&h.buf), Some((2, 11)));
    assert_eq!(h.keys("d").state(), "a | x");
    let mut h = Harness::new("|a foo b foo x");
    h.keys("/foo<CR>$gN");
    assert_eq!((h.vim.anchor, h.vim.cursor), (10, 8));
    h.keys("gN");
    assert_eq!((h.vim.anchor, h.vim.cursor), (10, 2));

    let mut h = Harness::new("|a foo b");
    h.keys("/foo<CR>xgn");
    assert_eq!(h.vim.message.as_deref(), Some("Pattern not found: foo"));
    assert_eq!(h.vim.mode, Mode::Normal);
}

#[test]
fn the_last_substitute_runs_again() {
    // On the cursor's line, with no flags.
    check("|a a\na a", ":s/a/b/g<CR>j&", "b b\n|b a");
    check("|a a a", ":s/a/b/<CR>&.", "|b b b");
    // On every line, with the flags.
    check("|a a\na a\na a", ":s/a/b/g<CR>g&", "b b\nb b\n|b b");
    check("|a a\nA a", ":s/a/b/gi<CR>g&", "b b\n|b b");
    // From the command line, with a range.
    check("|a a\na a", ":s/a/b/g<CR>:2&&<CR>", "b b\n|b b");
    check("|a a\na a", ":s/a/b/g<CR>:2&<CR>", "b b\n|b a");
    check("|a a\na a\na a", ":s/a/b/<CR>:2,3&<CR>", "b a\nb a\n|b a");
    check("|a a\na a", ":s/a/b/<CR>j&u", "b a\n|a a");

    let mut h = Harness::new("|a");
    h.keys("&");
    assert_eq!(h.vim.message.as_deref(), Some("No substitute to do again"));
    h.keys("g&");
    assert_eq!(h.vim.message.as_deref(), Some("No substitute to do again"));
    // The pattern of a `:s` that took it from the last search.
    check("|a x\nb x", "/x<CR>:s//y/<CR>j&", "a y\n|b y");
}

#[test]
fn small_motions() {
    check("|ab cd  ", "g_", "ab c|d  ");
    check("|ab cd  ", "dg_", "|  ");
    check("|a\nbc  ", "2g_", "a\nb|c  ");
    check("|  ", "g_", "|  ");
    check("a|b cd\t", "vg_d", "a|\t");

    // Out to the bracket with no partner on this side.
    check("f(a, (b), |c)", "[(", "f|(a, (b), c)");
    check("f(|a, (b), c) x", "])", "f(a, (b), c|) x");
    check("f(a, g(|b))", "[(", "f(a, g|(b))");
    check("f(a, g(|b))", "2[(", "f|(a, g(b))");
    check("f(a, g(|b)) x", "2])", "f(a, g(b)|) x");
    check("{ a { b } |c }", "[{", "|{ a { b } c }");
    check("{ |a { b } c }", "]}", "{ a { b } c |}");
    check("{\n  a (\n  |b\n}", "[{", "|{\n  a (\n  b\n}");
    // On a bracket: the one outside it.
    check("f(a, |(b))", "[(", "f|(a, (b))");
    // None: nothing.
    check("a |b", "[(", "a |b");
    check("(a) |b", "[(", "(a) |b");
    check("f(|a)", "3[(", "f(|a)");
    check("a |b {", "]}", "a |b {");
    // After an operator: up to it.
    check("f(a, |b)", "d[(", "f|b)");
    check("f(|a, b) x", "d])", "f(|) x");
}

#[test]
fn a_command_runs_on_the_lines_with_a_pattern() {
    check("|ax\nb\ncx\nd", ":g/x/d<CR>", "b\n|d");
    check("|ax\nb\ncx\nd", ":v/x/d<CR>", "ax\n|cx");
    check("|ax\nb\ncx\nd", ":g!/x/d<CR>", "ax\n|cx");
    check("|ax\nb\ncx", ":g/x/norm Aend<CR>", "axend\nb\ncxen|d");
    check("|ax a\nb a\ncx a", ":g/x/s/a/b/<CR>", "bx a\nb a\n|cx b");
    check("|ax\nbx\ncx\ndx\nex", ":2,4g/x/d<CR>", "ax\n|ex");
    // Another delimiter, and the delimiter in the pattern.
    check("|a/b\nc", ":g#/#d<CR>", "|c");
    check("|a/b\nc", ":g/\\//d<CR>", "|c");
    // The pattern of the last search.
    check("|ax\nb\ncx", "/x<CR>:g//d<CR>", "|b");
    // Every line has it: the last line can go too.
    check("|a\nb\nc", ":g/./d<CR>", "|");
    // A line that a command took out before its turn is passed over.
    check("|x1\nx2\nx3\nx4", ":g/x/.,+1d<CR>", "|");
    check("|x1\nx2\nx3\ny", ":g/x/.,+1d<CR>", "|");
    check("|x1\nx2\ny\nx3", ":g/x/j<CR>", "x1 x2\ny\n|x3");
    // The lines are found before any command runs.
    check("|x\ny", ":g/x/s/x/y/<CR>:g/y/s/y/x/<CR>", "x\n|x");
    check("|a\nb\nc", ":g/^/m0<CR>", "|c\nb\na");
    check("|ax\nb", ":g/x/t.<CR>", "ax\n|ax\nb");
    check("|ax\nb\ncx", ":g/x/norm O-<CR>", "-\nax\nb\n|-\ncx");
    // All of it is one step to undo.
    check("|ax\nb\ncx\nd", ":g/x/d<CR>u", "|ax\nb\ncx\nd");
    check("|ax\nb\ncx", ":g/x/norm Aend<CR>u", "|ax\nb\ncx");
    // What `.` does again is the last change that the keys made.
    check("|ax\nb\ncx", ":g/x/norm Aend<CR>k.", "axend\nben|d\ncxend");
    // A command that the keys did not end is not one to do again.
    check("|ax\nb\ncx", ":g/x/d<CR>ix<Esc>:g/b/norm 0d<CR>.", "|xxb");

    let mut h = Harness::new("|ax\nb");
    // With no command, nothing.
    assert_eq!(h.keys(":g/x/<CR>").state(), "|ax\nb");
    h.keys(":g/q/d<CR>");
    assert_eq!(h.vim.message.as_deref(), Some("Pattern not found: q"));
    h.keys(":v/./d<CR>");
    assert_eq!(
        h.vim.message.as_deref(),
        Some("Pattern is in every line: .")
    );
    h.keys(":g/x/g/x/d<CR>");
    assert_eq!(
        h.vim.message.as_deref(),
        Some("A :g cannot run inside another")
    );
    h.keys(":g x<CR>");
    assert_eq!(
        h.vim.message.as_deref(),
        Some("A :g needs a pattern, as /pattern/")
    );
    assert_eq!(h.state(), "|ax\nb");
    // A command that is not the engine's goes to the host, once a line.
    h.effects.clear();
    h.keys("yyp:g/x/w<CR>");
    assert_eq!(h.effects, [host_ex("w"), host_ex("w")]);
}

#[test]
fn keys_are_typed_on_lines() {
    check("|a\nb\nc", ":%norm I- <CR>", "- a\n- b\n-| c");
    check("a b\n|c d\ne f", ":norm dw<CR>", "a b\n|d\ne f");
    check("|a b\nc d\ne f", ":2,3normal wD<CR>", "a b\nc \ne| ");
    // From the start of the line, whatever the cursor's column was.
    check("ab |cd", ":norm x<CR>", "|b cd");
    // Keys as a binding writes them.
    check("|a\nb", ":%norm Ax<lt>Esc>0iy<CR>", "yax\n|ybx");
    check("|1\n5", ":%norm <lt>C-a><CR>", "2\n|6");
    // A command that is not done is given up: the next line starts anew.
    check("|ab\ncd", ":%norm xd<CR>", "b\n|d");
    check("|ab\ncd", ":%norm x2<CR>", "b\n|d");
    check("|ab\ncd", ":%norm xv<CR>", "b\n|d");
    check("|ab\ncd", ":%norm x:d<CR>", "b\n|d");
    check("|ab\ncd", ":%norm x\"a<CR>x", "b\n|");
    // A line that the keys took out is passed over; one they put in is
    // not gone to.
    check("|a\nb\nc\nd", ":%norm dd<CR>", "|");
    check("|a\nb", ":%norm ox<CR>", "a\nx\nb\n|x");
    check("|a\nb\nc\nd", ":%norm J<CR>", "a b\nc| d");
    // The command line, a macro and `.` are keys like the others.
    check("|a\nb\nc", ":%norm :s/$/!/<lt>CR><CR>", "a!\nb!\n|c!");
    check("|a\nb\nc", "qqA!<Esc>q:2,3norm @q<CR>", "a!\nb!\nc|!");
    check("|a\nb\nc", "A!<Esc>:2,3norm .<CR>", "a!\nb!\nc|!");
    // `.` is still the change it was.
    check("|a\nb\nc", "A!<Esc>:2norm .<CR>j.", "a!\nb!\nc|!");
    // One step to undo; `.` does the last of the changes again.
    check("|a\nb\nc", ":%norm I- <CR>u", "|a\nb\nc");
    check("|a\nb\nc", ":norm Ax<CR>j.j.", "ax\nbx\nc|x");
    check("|a b\nc d\ne f", ":1,2norm xw<CR>j.", " b\n d\ne|f");
    // The keys after the command line's are read after it.
    let mut h = Harness::new("|a\nb");
    h.shared
        .keymap
        .bind_keys(MapMode::Normal, "Q", ":%norm Ax<CR>ggdd");
    assert_eq!(h.keys("Q").state(), "|bx");

    // A macro that runs itself through `:normal` comes to an end.
    let mut h = Harness::new("|a");
    h.keys("qq:norm @q<CR>q");
    h.keys("@q");
    assert_eq!(
        h.vim.message.as_deref(),
        Some("Too many :normal inside one another")
    );
    assert_eq!(h.vim.mode, Mode::Normal);
    assert_eq!(h.keys("x").state(), "|");
}

#[test]
fn lines_are_moved_copied_joined_and_put() {
    // Down, up, to the top, to the end.
    check("|a\nb\nc\nd", ":m 2<CR>", "b\n|a\nc\nd");
    check("a\nb\n|c\nd", ":m 1<CR>", "a\n|c\nb\nd");
    check("a\nb\n|c\nd", ":m 0<CR>", "|c\na\nb\nd");
    check("|a\nb\nc\nd", ":m $<CR>", "b\nc\nd\n|a");
    check("a\n|b\nc\nd", ":m+1<CR>", "a\nc\n|b\nd");
    check("a\n|b\nc\nd", ":m-2<CR>", "|b\na\nc\nd");
    check("|a\nb\nc\nd", "mxjj:m 'x<CR>", "a\n|c\nb\nd");
    // A range.
    check("|a\nb\nc\nd", ":1,2m $<CR>", "c\nd\na\n|b");
    check("|a\nb\nc\nd", ":3,4m 0<CR>", "c\n|d\na\nb");
    check("|a\nb\nc\nd", ":2,3move 4<CR>", "a\nd\nb\n|c");
    check("  |a\nb", ":m 2<CR>", "b\n  |a");
    // Where they are already.
    check("a\n|b\nc", ":m .<CR>", "a\n|b\nc");
    check("a\n|b\nc", ":m 1<CR>", "a\n|b\nc");
    check("|a\nb\nc", ":1,2m 2<CR>", "a\n|b\nc");
    check("|a\nb\nc\nd", ":m 2<CR>u", "|a\nb\nc\nd");

    let mut h = Harness::new("|a\nb\nc\nd");
    h.keys(":1,3m 2<CR>");
    assert_eq!(
        h.vim.message.as_deref(),
        Some("Lines cannot move into themselves")
    );
    h.keys(":m x<CR>");
    assert_eq!(h.vim.message.as_deref(), Some("Not an address: x"));
    assert_eq!(h.state(), "|a\nb\nc\nd");

    check("|a\nb\nc", ":t .<CR>", "a\n|a\nb\nc");
    check("|a\nb\nc", ":t $<CR>", "a\nb\nc\n|a");
    check("a\nb\n|c", ":t 0<CR>", "|c\na\nb\nc");
    check("|a\nb\nc", ":1,2co 3<CR>", "a\nb\nc\na\n|b");
    check("|a\nb\nc", ":1,2copy 1<CR>", "a\na\n|b\nb\nc");
    check("|a\nb\nc", ":2,3t0<CR>", "b\n|c\na\nb\nc");
    check("|a\nb\nc", ":t.<CR>u", "|a\nb\nc");

    check("|a\n  b\nc", ":j<CR>", "a| b\nc");
    check("|a\n  b\nc", ":j!<CR>", "a|  b\nc");
    check("|a\nb\nc\nd", ":1,3j<CR>", "a b| c\nd");
    check("|a\nb\nc\nd", ":2,3join!<CR>", "a\nb|c\nd");
    check("a\n|b", ":j<CR>", "a\n|b");
    check("|a\nb\nc", ":1,3j<CR>u", "|a\nb\nc");

    // A register as lines, whatever it was yanked as.
    check("|ab cd\ne", "yiw:pu<CR>", "ab cd\n|ab\ne");
    check("|ab cd\ne", "yiw:pu!<CR>", "|ab\nab cd\ne");
    check("|ab\ncd\ne", "yj:3pu<CR>", "ab\ncd\ne\nab\n|cd");
    check("|ab\ncd", "\"ayiwj\"byiw:pu a<CR>", "ab\ncd\n|ab");
    check("|ab\ncd", "\"ayiwj:1put! a<CR>", "|ab\nab\ncd");
    check("  |ab", "yy:pu<CR>", "  ab\n  |ab");
    check("|ab", "yiw:pu<CR>u", "|ab");
    let mut h = Harness::new("|a");
    h.keys(":pu q<CR>");
    assert_eq!(h.vim.message.as_deref(), Some("Nothing in register q"));
    h.keys(":pu xy<CR>");
    assert_eq!(h.vim.message.as_deref(), Some("Not a register: xy"));
}

#[test]
fn lines_are_sorted() {
    check("c\n|b\nA\nb", ":sort<CR>", "|A\nb\nb\nc");
    check("c\n|b\nA\nb", ":sort!<CR>", "|c\nb\nb\nA");
    check("|a10\na9\nx\n-3", ":sort n<CR>", "|x\n-3\na9\na10");
    check("|b\na\nb\na", ":sort u<CR>", "|a\nb");
    check("|b\nC\na", ":sort i<CR>", "|a\nb\nC");
    check("|B\na\nb", ":sort iu<CR>", "|a\nB");
    check("|a2z\nb1y\nc3x", ":sort /\\d+/<CR>", "|c3x\nb1y\na2z");
    check("|a2z\nb10y\nc1x", ":sort r /\\d+/<CR>", "|c1x\nb10y\na2z");
    check("|a2z\nb10y\nc1x", ":sort nr /\\d+/<CR>", "|c1x\na2z\nb10y");
    check("|a2\nb1", "/\\d<CR>gg:sort r //<CR>", "|b1\na2");
    // Lines that compare the same keep their order.
    check("|b 2\na 1\nb 1", ":sort /\\w /<CR>", "|a 1\nb 1\nb 2");
    check("|b 2\na 1\nb 1", ":sort! n<CR>", "|b 2\na 1\nb 1");
    // A range; the short name.
    check("|d\nc\nb\na", ":2,3sort<CR>", "d\n|b\nc\na");
    check("d\nc\n|b\na", ":sor<CR>", "|a\nb\nc\nd");
    check("|b\na", ":sort<CR>u", "|b\na");
    // In order already: no change to undo.
    check("|a\nb", "x:sort<CR>u", "|a\nb");

    let mut h = Harness::new("|b\na");
    h.keys(":sort q<CR>");
    assert_eq!(h.vim.message.as_deref(), Some("Not a way to sort: q"));
    assert_eq!(h.state(), "|b\na");
}

#[test]
fn ex_commands_name_a_register_or_a_mark() {
    check("|a\nb\nc", ":2d x<CR>\"xP", "a\n|b\nc");
    check("|a\nb\nc", ":2,3delete x<CR>\"xp", "a\n|b\nc");
    check("|a\nb\nc", ":2y x<CR>:1yank<CR>\"xp", "a\n|b\nb\nc");
    // A capital adds to the register.
    check("|a\nb\nc", ":1y x<CR>:3y X<CR>\"xP", "a\nb\n|a\nc\nc");
    // The lines of a mark, and of the last change.
    check("|a\nb\nc\nd", ":3k x<CR>:'xd<CR>", "a\nb\n|d");
    check("|a\nb\nc\nd", ":3mark x<CR>'x", "a\nb\n|c\nd");
    check("a\n|b\nc\nd", ":k x<CR>G:'x,.d<CR>", "|a");
    check("|a\nb\nc\nd", "jmxjmy:'x,'yd<CR>", "a\n|d");
    check("|a\nb\nc", "jx:'.,$d<CR>", "|a");

    let mut h = Harness::new("|a\nb");
    h.keys(":d xy<CR>");
    assert_eq!(h.vim.message.as_deref(), Some("Not a register: xy"));
    h.keys(":d :<CR>");
    assert_eq!(
        h.vim.message.as_deref(),
        Some("Register : cannot be written")
    );
    h.keys(":k 1<CR>");
    assert_eq!(h.vim.message.as_deref(), Some("Not a mark: 1"));
    assert_eq!(h.state(), "|a\nb");
    // Longer names are the host's, and the engine's names with a `!`
    // that means nothing to them.
    h.effects.clear();
    h.keys(":sort-lines<CR>:m_x<CR>:d!<CR>:mks<CR>:j 3<CR>");
    assert_eq!(
        h.effects,
        [
            host_ex("sort-lines"),
            host_ex("m_x"),
            host_ex("d!"),
            host_ex("mks"),
            host_ex("j 3")
        ]
    );
}

#[test]
fn the_host_gets_the_range_of_an_ex_command() {
    let ex = |range: Option<(usize, usize)>, line: &str| Effect::Ex {
        range,
        line: line.to_string(),
    };
    let mut h = Harness::new("|a\nb\nc\nd");
    h.keys(":w<CR>:2,4format<CR>:%!sort -r<CR>:3r  x.txt <CR>:.,+1 user.cmd! a<CR>");
    assert_eq!(
        h.effects,
        [
            ex(None, "w"),
            ex(Some((1, 3)), "format"),
            ex(Some((0, 3)), "!sort -r"),
            ex(Some((2, 2)), "r  x.txt"),
            ex(Some((0, 1)), "user.cmd! a"),
        ]
    );
    // The lines of the last selection, and of marks.
    h.effects.clear();
    h.keys("jVj:fmt<CR>ggjmxG:'x,.fmt<CR>");
    h.effects
        .retain(|effect| matches!(effect, Effect::Ex { .. }));
    assert_eq!(
        h.effects,
        [ex(Some((1, 2)), "fmt"), ex(Some((1, 3)), "fmt")]
    );
    // In `:g`, with the line it was run on only if the command says so.
    h.effects.clear();
    h.keys(":g/[bc]/.fmt<CR>:g/b/fmt<CR>");
    assert_eq!(
        h.effects,
        [
            ex(Some((1, 1)), "fmt"),
            ex(Some((2, 2)), "fmt"),
            ex(None, "fmt")
        ]
    );
}

#[test]
fn the_host_does_some_operators() {
    let operate = |name: &str, start: usize, end: usize, linewise: bool| Effect::Operate {
        name: name.to_string(),
        start,
        end,
        linewise,
    };
    let mut h = Harness::new("a\n\nb|c d\nef\n\ng");
    h.shared.define_operator("user.sort");
    for mode in [MapMode::Normal, MapMode::Visual, MapMode::Operator] {
        h.shared.keymap.bind(mode, "gs", "user.sort");
    }
    // A text object, the lines of it; the text is as it was, and the
    // cursor at the start.
    h.keys("gsip");
    assert_eq!(h.effects, [operate("user.sort", 3, 10, true)]);
    assert_eq!(h.state(), "a\n\n|bc d\nef\n\ng");
    assert_eq!(h.vim.mode, Mode::Normal);
    // Characters, the end not counted in.
    h.effects.clear();
    h.keys("wgsiw");
    assert_eq!(h.effects, [operate("user.sort", 6, 7, false)]);
    // Its key again: the line. With a count, so many lines.
    h.effects.clear();
    h.keys("gss2gss");
    assert_eq!(
        h.effects,
        [
            operate("user.sort", 3, 7, true),
            operate("user.sort", 3, 10, true)
        ]
    );
    // A count and a motion over lines.
    h.effects.clear();
    h.keys("gg3gsj");
    h.effects
        .retain(|effect| !matches!(effect, Effect::Jump { .. }));
    assert_eq!(h.effects, [operate("user.sort", 0, 10, true)]);
    // `.` gives it again from where the cursor is.
    h.effects.clear();
    h.keys("jj.");
    assert_eq!(h.effects, [operate("user.sort", 3, 13, true)]);
    // What is selected: characters, lines, or the lines of a block.
    h.effects.clear();
    h.keys("vlgs");
    assert_eq!(h.vim.mode, Mode::Normal);
    h.keys("Vjgs");
    h.keys("l<C-v>jlgs");
    assert_eq!(
        h.effects,
        [
            operate("user.sort", 3, 5, false),
            operate("user.sort", 3, 10, true),
            operate("user.sort", 3, 10, true)
        ]
    );
    assert_eq!(h.state(), "a\n\n|bc d\nef\n\ng");
    // `gv` is what was selected: here the block, one column wide.
    assert_eq!(h.keys("gvd").state(), "a\n\nb| d\ne\n\ng");

    // The engine's two: `=` for the host to format.
    let mut h = Harness::new("a\n\nb|c d\nef\n\ng");
    h.keys("=ip==");
    assert_eq!(
        h.effects,
        [
            operate("operator.format", 3, 10, true),
            operate("operator.format", 3, 7, true)
        ]
    );
    // `!` opens the command line on the lines.
    h.keys("!ip");
    assert_eq!(h.vim.cmdline(), Some((':', "3,4!")));
    h.keys("sort<CR>");
    h.keys("j!!<Esc>");
    h.keys("gg2!!");
    assert_eq!(h.vim.cmdline(), Some((':', "1,2!")));
    h.keys("<Esc>jjvj!");
    assert_eq!(h.vim.cmdline(), Some((':', "3,4!")));
    assert_eq!(h.vim.mode, Mode::Command);
    h.keys("<Esc>!G");
    assert_eq!(h.vim.cmdline(), Some((':', "4,6!")));
    h.keys("<Esc>");
    assert_eq!(h.vim.mode, Mode::Normal);
    h.effects
        .retain(|effect| matches!(effect, Effect::Ex { .. }));
    assert_eq!(
        h.effects,
        [Effect::Ex {
            range: Some((2, 3)),
            line: "!sort".to_string()
        }]
    );

    // A name the host no longer has as an operator is a command again.
    let mut h = Harness::new("|a");
    h.shared.define_operator("user.sort");
    h.shared.keymap.bind(MapMode::Normal, "gs", "user.sort");
    h.shared.forget_operators();
    h.keys("gs");
    assert_eq!(
        h.effects,
        [Effect::Command {
            name: "user.sort".to_string(),
            count: None
        }]
    );
}

#[test]
fn lines_are_broken_again() {
    let check = |before: &str, keys: &str, after: &str| {
        let mut h = Harness::new(before);
        h.lang.text_width = 12;
        h.lang.line_comment = Some("//".to_string());
        h.keys(keys);
        assert_eq!(h.state(), after, "keys: {keys}");
    };
    // `gq`: the cursor goes to the last of the lines.
    check(
        "aa |bb cc dd ee\nff\n\ngg",
        "gqip",
        "aa bb cc dd\n|ee ff\n\ngg",
    );
    check("|aa\nbb\ncc\n\ndd", "gqip", "|aa bb cc\n\ndd");
    check("  aa bb |cc dd ee", "gqq", "  aa bb cc\n  |dd ee");
    check("|aa bb cc dd ee\nff", "gqgq", "aa bb cc dd\n|ee\nff");
    check("|aa\nbb\ncc\ndd", "2gqq", "|aa bb\ncc\ndd");
    check("|aa\nbb\ncc\ndd", "gqj", "|aa bb\ncc\ndd");
    check("aa\n|bb\ncc\ndd", "Vjgq", "aa\n|bb cc\ndd");
    check("a|a\nbb\ncc", "<C-v>jgq", "|aa bb\ncc");
    // A motion in a line takes the line.
    check("|aa bb cc dd ee", "gq$", "aa bb cc dd\n|ee");
    // A comment keeps what its lines start with.
    check(
        "// aa |bb cc dd\n// ee\nlet a = 1;",
        "gqip",
        "// aa bb cc\n// dd ee\n|let a = 1;",
    );
    check(
        "// aa |bb cc dd\n// ee\nx",
        "gqj",
        "// aa bb cc\n|// dd ee\nx",
    );

    // `gw`: the cursor stays on the text it was on.
    check("aa bb cc dd |ee\nff", "gwip", "aa bb cc dd\n|ee ff");
    check("aa bb cc d|d ee\nff", "gwip", "aa bb cc d|d\nee ff");
    check("aa\nb|b\n\ncc", "gwip", "aa b|b\n\ncc");
    check("aa bb cc dd e|e", "gww", "aa bb cc dd\ne|e");
    check("aa\nbb\nc|c", "vkkgw", "a|a bb cc");

    // One step to undo, and `.` does the same to other lines, even after
    // lines that were as they are to be.
    check(
        "aa |bb cc dd ee\n\nff gg hh ii jj",
        "gqipu",
        "aa |bb cc dd ee\n\nff gg hh ii jj",
    );
    check(
        "aa |bb cc dd ee\n\nff gg hh ii jj",
        "gqip}j.",
        "aa bb cc dd\nee\n\nff gg hh ii\n|jj",
    );
    check("|aa\n\nbb cc dd ee ff", "gqipjj.", "aa\n\nbb cc dd ee\n|ff");

    // Chinese, two cells a char.
    check("|一二三四五六七八", "gqq", "一二三四五六\n|七八");
}
