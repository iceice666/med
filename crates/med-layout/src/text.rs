//! Text as cells: how wide each char is, and where lines are broken.

use unicode_width::UnicodeWidthChar;

/// What a char shows as, in one or two cells: with the chars of no width
/// that follow it, which are drawn over it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Glyph {
    pub text: String,
    /// 1 or 2.
    pub width: usize,
    /// The run it is from, for its color.
    pub run: usize,
}

impl Glyph {
    fn is_space(&self) -> bool {
        self.text == " "
    }
}

/// How many cells a char takes: two for most of Chinese, Japanese and
/// Korean, none for one that is drawn over the char before it.
pub fn char_width(c: char) -> usize {
    match c {
        '\t' => 1,
        c if c.is_control() => 0,
        c => c.width().unwrap_or(0),
    }
}

/// How many cells some text takes.
pub fn width(text: &str) -> usize {
    text.chars().map(char_width).sum()
}

/// The cell the char at `char` starts at, in a line of text; past the
/// end, the cells there would be.
pub fn cell_of(line: &str, char: usize) -> usize {
    let mut chars = line.chars();
    let before: usize = chars.by_ref().take(char).map(char_width).sum();
    before + char.saturating_sub(line.chars().count())
}

/// The char a cell is part of, in a line of text; past the end, as if it
/// went on in spaces.
pub fn char_at(line: &str, cell: usize) -> usize {
    let mut at = 0;
    for (index, c) in line.chars().enumerate() {
        let width = char_width(c);
        if width > 0 && cell < at + width {
            return index;
        }
        at += width;
    }
    line.chars().count() + cell.saturating_sub(at)
}

/// The text of runs as lines of glyphs, split where it says `\n`. A tab
/// is a space; other control chars are left out.
/// How far apart the stops are that a tab goes to, in cells.
const TAB: usize = 4;

pub(crate) fn glyph_lines(runs: &[&str]) -> Vec<Vec<Glyph>> {
    let mut lines: Vec<Vec<Glyph>> = vec![Vec::new()];
    for (run, text) in runs.iter().enumerate() {
        for c in text.chars() {
            if c == '\n' {
                lines.push(Vec::new());
                continue;
            }
            let line = lines.last_mut().expect("there is always a line");
            if c == '\t' {
                // To the next stop: every TAB cells from the line's start.
                let room = TAB - line_width(line) % TAB;
                line.extend((0..room).map(|_| Glyph {
                    text: " ".to_string(),
                    width: 1,
                    run,
                }));
                continue;
            }
            match char_width(c) {
                0 if c.is_control() => {}
                0 => {
                    if let Some(last) = line.last_mut() {
                        last.text.push(c);
                    }
                }
                width => line.push(Glyph {
                    text: c.to_string(),
                    width,
                    run,
                }),
            }
        }
    }
    lines
}

pub(crate) fn line_width(line: &[Glyph]) -> usize {
    line.iter().map(|g| g.width).sum()
}

/// Whether a line may be broken before the glyph at `at`: after a space,
/// or on either side of a wide char, as Chinese is broken anywhere.
fn breaks_before(line: &[Glyph], at: usize) -> bool {
    at > 0
        && at < line.len()
        && (line[at - 1].is_space() || line[at - 1].width > 1 || line[at].width > 1)
}

/// A line broken into lines no wider than `width`: between words where it
/// can, inside a word that is wider by itself. The spaces a line was
/// broken at are left out.
pub(crate) fn wrap(line: &[Glyph], width: usize) -> Vec<Vec<Glyph>> {
    let width = width.max(1);
    let mut lines = Vec::new();
    let mut start = 0;
    while start < line.len() {
        let mut used = 0;
        let mut end = start;
        let mut last_break = None;
        while end < line.len() && used + line[end].width <= width {
            if end > start && breaks_before(line, end) {
                last_break = Some(end);
            }
            used += line[end].width;
            end += 1;
        }
        if end < line.len() {
            // What did not fit starts with a space: the line ends before it.
            if line[end].is_space() || breaks_before(line, end) {
                last_break = Some(end);
            }
            if let Some(at) = last_break {
                end = at;
            }
            // Not even one glyph fits: it goes on its own.
            end = end.max(start + 1);
        }
        let mut kept = &line[start..end];
        while kept.last().is_some_and(Glyph::is_space) && end < line.len() {
            kept = &kept[..kept.len() - 1];
        }
        lines.push(kept.to_vec());
        start = end;
        while start < line.len() && line[start].is_space() {
            start += 1;
        }
    }
    if lines.is_empty() {
        lines.push(Vec::new());
    }
    lines
}

/// The widest a line can be broken down to: its widest word.
pub(crate) fn min_width(line: &[Glyph]) -> usize {
    let mut widest = 0;
    let mut word = 0;
    for (at, glyph) in line.iter().enumerate() {
        if breaks_before(line, at) {
            word = 0;
        }
        if !glyph.is_space() {
            word += glyph.width;
            widest = widest.max(word);
        }
    }
    widest
}

/// A line cut to `width` cells, its end an ellipsis if anything was cut.
pub(crate) fn truncate(line: &[Glyph], width: usize) -> Vec<Glyph> {
    if line_width(line) <= width {
        return line.to_vec();
    }
    if width == 0 {
        return Vec::new();
    }
    let mut kept = Vec::new();
    let mut used = 0;
    for glyph in line {
        if used + glyph.width > width - 1 {
            break;
        }
        used += glyph.width;
        kept.push(glyph.clone());
    }
    let run = kept.last().or(line.first()).map_or(0, |g| g.run);
    kept.push(Glyph {
        text: "…".to_string(),
        width: 1,
        run,
    });
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(lines: &[Vec<Glyph>]) -> Vec<String> {
        lines
            .iter()
            .map(|line| line.iter().map(|g| g.text.as_str()).collect())
            .collect()
    }

    fn one(source: &str) -> Vec<Glyph> {
        glyph_lines(&[source]).remove(0)
    }

    #[test]
    fn chinese_takes_two_cells() {
        assert_eq!(width("a中b"), 4);
        assert_eq!(width("e\u{301}"), 1);
        assert_eq!(cell_of("a中b", 2), 3);
        assert_eq!(cell_of("ab", 4), 4);
        assert_eq!(char_at("a中b", 1), 1);
        assert_eq!(char_at("a中b", 2), 1);
        assert_eq!(char_at("a中b", 3), 2);
        assert_eq!(char_at("ab", 5), 5);
        // A mark over a letter is part of its glyph.
        assert_eq!(text(&[one("e\u{301}x")]), ["e\u{301}x"]);
    }

    #[test]
    fn a_tab_goes_to_the_next_stop() {
        assert_eq!(text(&[one("\tx")]), ["    x"]);
        assert_eq!(text(&[one("ab\tx")]), ["ab  x"]);
        assert_eq!(text(&[one("abcd\tx")]), ["abcd    x"]);
    }

    #[test]
    fn lines_are_broken_between_words() {
        let line = one("one two three");
        assert_eq!(text(&wrap(&line, 7)), ["one two", "three"]);
        assert_eq!(text(&wrap(&line, 5)), ["one", "two", "three"]);
        // A word wider than the line is broken inside.
        assert_eq!(text(&wrap(&one("abcdefg"), 3)), ["abc", "def", "g"]);
        // Chinese anywhere, never in the middle of a char.
        assert_eq!(text(&wrap(&one("中文標題"), 5)), ["中文", "標題"]);
        assert_eq!(text(&wrap(&one(""), 5)), [""]);
        assert_eq!(min_width(&line), 5);
        assert_eq!(min_width(&one("中文")), 2);
    }

    #[test]
    fn a_cut_line_ends_in_an_ellipsis() {
        assert_eq!(text(&[truncate(&one("abcdef"), 4)]), ["abc…"]);
        assert_eq!(text(&[truncate(&one("abc"), 3)]), ["abc"]);
        // A wide char that would not fit before the ellipsis goes.
        assert_eq!(text(&[truncate(&one("a中文"), 3)]), ["a…"]);
        assert_eq!(text(&[truncate(&one("abc"), 0)]), [""]);
    }
}
