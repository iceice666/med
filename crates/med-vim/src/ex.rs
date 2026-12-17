//! Parsing for the bits of the ex command line the engine runs itself:
//! line ranges, `:s`, `:g`, `:sort`, and search patterns.

use regex::{Regex, RegexBuilder};

pub struct RangeCtx {
    pub cur: usize,
    pub last: usize,
    pub visual: Option<(usize, usize)>,
    /// The marks, each with the line it is on.
    pub marks: Vec<(char, usize)>,
}

/// An address as a line counted from 1, so that `0` is the place before
/// the first line. It can be before that, or past the last line.
fn parse_line<'a>(s: &'a str, cx: &RangeCtx) -> (Option<i64>, &'a str) {
    let digits = s.bytes().take_while(u8::is_ascii_digit).count();
    let mark = |name: char| {
        let found = cx.marks.iter().find(|(mark, _)| *mark == name);
        found.map(|(_, line)| *line as i64 + 1)
    };
    let mut chars = s.chars();
    let (mut base, mut rest) = if digits > 0 {
        let n: i64 = s[..digits].parse().unwrap_or(i64::MAX / 2);
        (Some(n), &s[digits..])
    } else if let Some(rest) = s.strip_prefix('.') {
        (Some(cx.cur as i64 + 1), rest)
    } else if let Some(rest) = s.strip_prefix('$') {
        (Some(cx.last as i64 + 1), rest)
    } else if let Some(rest) = s.strip_prefix("'<") {
        match cx.visual {
            Some((a, _)) => (Some(a as i64 + 1), rest),
            None => return (None, s),
        }
    } else if let Some(rest) = s.strip_prefix("'>") {
        match cx.visual {
            Some((_, b)) => (Some(b as i64 + 1), rest),
            None => return (None, s),
        }
    } else if let (Some('\''), Some(name)) = (chars.next(), chars.next()) {
        match mark(name) {
            Some(line) => (Some(line), chars.as_str()),
            None => return (None, s),
        }
    } else {
        (None, s)
    };
    loop {
        let sign = match rest.as_bytes().first() {
            Some(b'+') => 1i64,
            Some(b'-') => -1i64,
            _ => break,
        };
        let after = &rest[1..];
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        let n: i64 = if digits > 0 {
            after[..digits].parse().unwrap_or(i64::MAX / 2)
        } else {
            1
        };
        let from = base.unwrap_or(cx.cur as i64 + 1);
        base = Some(from.saturating_add(sign * n));
        rest = &after[digits..];
    }
    (base, rest)
}

fn parse_addr<'a>(s: &'a str, cx: &RangeCtx) -> (Option<usize>, &'a str) {
    let (line, rest) = parse_line(s, cx);
    (line.map(|n| (n.max(1) as usize - 1).min(cx.last)), rest)
}

/// The address `:m` and `:t` put lines below: how many lines are above
/// that place, so `0` is the top of the file. `None` when `input` is
/// not an address and nothing more.
pub fn parse_dest(input: &str, cx: &RangeCtx) -> Option<usize> {
    let (line, rest) = parse_line(input.trim(), cx);
    let line = line.filter(|_| rest.trim().is_empty())?;
    Some(line.clamp(0, cx.last as i64 + 1) as usize)
}

/// Parse a leading line range. Returns 0-based inclusive lines and the rest
/// of the command.
pub fn parse_range<'a>(input: &'a str, cx: &RangeCtx) -> (Option<(usize, usize)>, &'a str) {
    if let Some(rest) = input.strip_prefix('%') {
        return (Some((0, cx.last)), rest);
    }
    let (first, rest) = parse_addr(input, cx);
    let Some(a) = first else {
        return (None, input);
    };
    if let Some(after) = rest.strip_prefix(',') {
        let (second, rest) = parse_addr(after, cx);
        let b = second.unwrap_or(cx.cur);
        (Some((a.min(b), a.max(b))), rest)
    } else {
        (Some((a, a)), rest)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Substitute {
    pub pattern: String,
    /// Already translated to the `regex` crate's replacement syntax.
    pub replacement: String,
    pub global: bool,
    pub ignore_case: bool,
}

/// Parse `s/pat/rep/flags` (any punctuation delimiter). `None` if `cmd` is
/// not a substitute command.
pub fn parse_substitute(cmd: &str) -> Option<Substitute> {
    let rest = cmd.strip_prefix('s')?;
    let delim = rest.chars().next()?;
    if delim.is_alphanumeric() || delim.is_whitespace() || delim == '"' || delim == '|' {
        return None;
    }
    let mut parts: Vec<String> = vec![String::new()];
    let mut chars = rest[delim.len_utf8()..].chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.peek() {
                Some(&n) if n == delim => {
                    parts.last_mut().unwrap().push(delim);
                    chars.next();
                }
                Some(&n) => {
                    let part = parts.last_mut().unwrap();
                    part.push('\\');
                    part.push(n);
                    chars.next();
                }
                None => parts.last_mut().unwrap().push('\\'),
            }
        } else if c == delim && parts.len() < 3 {
            parts.push(String::new());
        } else {
            parts.last_mut().unwrap().push(c);
        }
    }
    let pattern = parts[0].clone();
    let replacement = translate_replacement(parts.get(1).map_or("", String::as_str));
    let flags = parts.get(2).map_or("", String::as_str);
    Some(Substitute {
        pattern,
        replacement,
        global: flags.contains('g'),
        ignore_case: flags.contains('i'),
    })
}

/// The text between two of a delimiter, as `:g/pat/` and `:sort /pat/`
/// have it, and what comes after. `\` before the delimiter makes it a
/// character of the text. `None` if `input` does not start with a
/// delimiter: it is any character but a letter, a digit, a blank, `"`,
/// `|` and `\`.
pub fn parse_delimited(input: &str) -> Option<(String, &str)> {
    let delim = input.chars().next()?;
    if delim.is_alphanumeric() || delim.is_whitespace() || matches!(delim, '"' | '|' | '\\') {
        return None;
    }
    let body = &input[delim.len_utf8()..];
    let mut text = String::new();
    let mut chars = body.char_indices();
    while let Some((at, c)) = chars.next() {
        if c == delim {
            return Some((text, &body[at + c.len_utf8()..]));
        }
        if c != '\\' {
            text.push(c);
            continue;
        }
        match chars.next() {
            Some((_, next)) if next == delim => text.push(delim),
            Some((_, next)) => text.extend(['\\', next]),
            None => text.push('\\'),
        }
    }
    Some((text, ""))
}

/// How `:sort` puts lines in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sort {
    pub reverse: bool,
    pub ignore_case: bool,
    /// By the first number in what is compared.
    pub numeric: bool,
    /// Of lines that compare the same, keep the first.
    pub unique: bool,
    /// Compare what comes after the pattern's match, or with `matched`
    /// the match itself.
    pub pattern: Option<String>,
    pub matched: bool,
}

/// Parse what comes after `sort`: `!`, the flags `i`, `n`, `u` and `r`,
/// and a pattern between delimiters. `None` for anything else.
pub fn parse_sort(args: &str) -> Option<Sort> {
    let mut sort = Sort::default();
    let mut rest = args;
    if let Some(after) = rest.strip_prefix('!') {
        sort.reverse = true;
        rest = after;
    }
    loop {
        rest = rest.trim_start();
        let Some(c) = rest.chars().next() else {
            return Some(sort);
        };
        match c {
            'i' => sort.ignore_case = true,
            'n' => sort.numeric = true,
            'u' => sort.unique = true,
            'r' => sort.matched = true,
            _ => {
                let (pattern, after) = parse_delimited(rest)?;
                sort.pattern = Some(pattern);
                rest = after;
                continue;
            }
        }
        rest = &rest[1..];
    }
}

impl Sort {
    /// The lines in order. `last_pattern` is for an empty pattern.
    pub fn sorted(&self, lines: Vec<String>, last_pattern: Option<&str>) -> Vec<String> {
        let regex = match self.pattern.as_deref() {
            Some("") => last_pattern.map(|pattern| build_regex(pattern, false)),
            Some(pattern) => Some(build_regex(pattern, false)),
            None => None,
        };
        // What of a line is compared: with a pattern that is not in the
        // line, nothing.
        let part = |line: &str| -> String {
            let part = match &regex {
                None => line,
                Some(regex) => match (regex.find(line), self.matched) {
                    (Some(found), true) => found.as_str(),
                    (Some(found), false) => &line[found.end()..],
                    (None, _) => "",
                },
            };
            match self.ignore_case {
                true => part.to_lowercase(),
                false => part.to_string(),
            }
        };
        let mut keyed: Vec<(Key, String)> = lines
            .into_iter()
            .map(|line| {
                let part = part(&line);
                let key = match self.numeric {
                    true => Key::Number(first_number(&part)),
                    false => Key::Text(part),
                };
                (key, line)
            })
            .collect();
        // Lines that compare the same stay in the order they had.
        match self.reverse {
            true => keyed.sort_by(|a, b| b.0.cmp(&a.0)),
            false => keyed.sort_by(|a, b| a.0.cmp(&b.0)),
        }
        if self.unique {
            keyed.dedup_by(|next, kept| next.0 == kept.0);
        }
        keyed.into_iter().map(|(_, line)| line).collect()
    }
}

/// What `:sort` compares of a line. A line with no number comes before
/// every line that has one.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Number(Option<i64>),
    Text(String),
}

/// The first decimal number in `text`, with a `-` just before it as its
/// sign.
fn first_number(text: &str) -> Option<i64> {
    let start = text.find(|c: char| c.is_ascii_digit())?;
    let digits = text[start..].bytes().take_while(u8::is_ascii_digit).count();
    let size = text[start..start + digits].parse().unwrap_or(i64::MAX);
    match text[..start].ends_with('-') {
        true => Some(-size),
        false => Some(size),
    }
}

/// Vim replacement syntax (`\1`, `&`) → `regex` crate syntax (`${1}`, `${0}`).
fn translate_replacement(rep: &str) -> String {
    let mut out = String::new();
    let mut chars = rep.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some(d) if d.is_ascii_digit() => {
                    out.push_str("${");
                    out.push(d);
                    out.push('}');
                }
                Some('n') | Some('r') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            },
            '&' => out.push_str("${0}"),
            '$' => out.push_str("$$"),
            c => out.push(c),
        }
    }
    out
}

/// Compile a search pattern with smartcase. Patterns use Rust regex syntax;
/// vim's `\<`/`\>` word anchors and `\c`/`\C` case switches are accepted, and
/// anything that fails to compile is searched for literally.
pub fn build_regex(pattern: &str, ignore_case: bool) -> Regex {
    let mut pat = pattern.replace("\\<", "\\b").replace("\\>", "\\b");
    let mut case_insensitive = ignore_case || !pat.chars().any(char::is_uppercase);
    if pat.contains("\\c") {
        pat = pat.replace("\\c", "");
        case_insensitive = true;
    }
    if pat.contains("\\C") {
        pat = pat.replace("\\C", "");
        case_insensitive = false;
    }
    let build = |p: &str| {
        RegexBuilder::new(p)
            .case_insensitive(case_insensitive)
            .multi_line(true)
            .build()
    };
    build(&pat).unwrap_or_else(|_| build(&regex::escape(&pat)).expect("escaped pattern compiles"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cx() -> RangeCtx {
        RangeCtx {
            cur: 4,
            last: 9,
            visual: Some((2, 3)),
            marks: vec![('a', 6)],
        }
    }

    #[test]
    fn marks_and_destinations() {
        assert_eq!(parse_range("'a,'a+1d", &cx()), (Some((6, 7)), "d"));
        assert_eq!(parse_range("'bd", &cx()), (None, "'bd"));
        assert_eq!(parse_range("0", &cx()), (Some((0, 0)), ""));
        assert_eq!(parse_dest("0", &cx()), Some(0));
        assert_eq!(parse_dest(" 3 ", &cx()), Some(3));
        assert_eq!(parse_dest(".", &cx()), Some(5));
        assert_eq!(parse_dest("$", &cx()), Some(10));
        assert_eq!(parse_dest("99", &cx()), Some(10));
        assert_eq!(parse_dest("-2", &cx()), Some(3));
        assert_eq!(parse_dest(".-9", &cx()), Some(0));
        assert_eq!(parse_dest("'a", &cx()), Some(7));
        assert_eq!(parse_dest("", &cx()), None);
        assert_eq!(parse_dest("3x", &cx()), None);
    }

    #[test]
    fn delimited() {
        assert_eq!(parse_delimited("/a b/d"), Some(("a b".to_string(), "d")));
        assert_eq!(parse_delimited("#a/b#"), Some(("a/b".to_string(), "")));
        assert_eq!(
            parse_delimited(r"/a\/b\d/x"),
            Some((r"a/b\d".to_string(), "x"))
        );
        assert_eq!(parse_delimited("/open"), Some(("open".to_string(), "")));
        assert_eq!(parse_delimited("a/b/"), None);
        assert_eq!(parse_delimited(""), None);
    }

    #[test]
    fn sort() {
        let sorted = |args: &str, lines: &[&str]| {
            let lines = lines.iter().map(|line| line.to_string()).collect();
            parse_sort(args).unwrap().sorted(lines, None)
        };
        assert_eq!(sorted("", &["b", "a", "C"]), ["C", "a", "b"]);
        assert_eq!(sorted("!", &["b", "a", "C"]), ["b", "a", "C"]);
        assert_eq!(sorted(" i", &["b", "a", "C"]), ["a", "b", "C"]);
        assert_eq!(
            sorted("n", &["a10", "x", "a9", "-3"]),
            ["x", "-3", "a9", "a10"]
        );
        assert_eq!(sorted("u", &["b", "a", "b", "a"]), ["a", "b"]);
        assert_eq!(sorted("iu", &["B", "a", "b"]), ["a", "B"]);
        assert_eq!(sorted("nu", &["1b", "01a", "2"]), ["1b", "2"]);
        // After the pattern, or with `r` the match itself.
        assert_eq!(
            sorted(r"/\d+/", &["a2z", "b1y", "none"]),
            ["none", "b1y", "a2z"]
        );
        assert_eq!(
            sorted(r"r /\d+/", &["a2z", "b1y", "c10"]),
            ["b1y", "c10", "a2z"]
        );
        assert_eq!(sorted(r"n r /\d+/", &["a2", "c10"]), ["a2", "c10"]);
        assert_eq!(parse_sort("x"), None);
        assert_eq!(parse_sort("! n"), parse_sort("!n"));
    }

    #[test]
    fn ranges() {
        assert_eq!(parse_range("%s/a/b/", &cx()), (Some((0, 9)), "s/a/b/"));
        assert_eq!(parse_range("3", &cx()), (Some((2, 2)), ""));
        assert_eq!(parse_range("2,4d", &cx()), (Some((1, 3)), "d"));
        assert_eq!(parse_range(".,$d", &cx()), (Some((4, 9)), "d"));
        assert_eq!(parse_range("'<,'>s/x/y/", &cx()), (Some((2, 3)), "s/x/y/"));
        assert_eq!(parse_range(".,+2d", &cx()), (Some((4, 6)), "d"));
        assert_eq!(parse_range("w", &cx()), (None, "w"));
        assert_eq!(parse_range("999", &cx()), (Some((9, 9)), ""));
    }

    #[test]
    fn substitute() {
        let s = parse_substitute("s/a\\/b/[&]\\1/gi").unwrap();
        assert_eq!(s.pattern, "a/b");
        assert_eq!(s.replacement, "[${0}]${1}");
        assert!(s.global && s.ignore_case);
        assert!(parse_substitute("set nu").is_none());
        assert!(parse_substitute("sp").is_none());
        let s = parse_substitute("s#x#y").unwrap();
        assert_eq!(
            (s.pattern.as_str(), s.replacement.as_str(), s.global),
            ("x", "y", false)
        );
    }

    #[test]
    fn smartcase() {
        assert!(build_regex("foo", false).is_match("FOO"));
        assert!(!build_regex("Foo", false).is_match("foo"));
        assert!(build_regex("a(b", false).is_match("xa(b"));
        assert!(build_regex("\\<id\\>", false).is_match("an id here"));
        assert!(!build_regex("\\<id\\>", false).is_match("idle"));
    }
}
