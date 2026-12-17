//! `gq` and `gw`: break the lines of a paragraph again so that none is
//! wider than the text is to be.
//!
//! A paragraph is lines that follow each other with the same text
//! before what they say: their indentation, the token of a line comment
//! (`// `, `/// `, `# `), and `> ` for each level of a quote. A list item
//! (`- `, `* `, `+ `, `1. `, `1) `) starts a paragraph, and its other
//! lines go under its text. An empty line ends a paragraph and stays as
//! it is. So does a line with no letter and no digit (`---`, `}`), a
//! heading (`# Title`), a row of a table, and each line of a fenced
//! block of code.

/// How to break lines.
pub struct Reflow<'a> {
    /// The cells a line is to have at most.
    pub width: usize,
    pub tab_width: usize,
    /// The token that starts a line comment.
    pub comment: Option<&'a str>,
}

/// A line and a column of it, both counted in chars from 0.
pub type Place = (usize, usize);

/// A line in its parts: `lead`, `marker` and `text` make the line, less
/// the blanks at its end.
struct Parsed<'a> {
    /// Indentation, the comment's token, the marks of a quote.
    lead: &'a str,
    /// What starts a list item, with the blanks after it.
    marker: &'a str,
    text: &'a str,
}

/// Lines to fill as one.
struct Paragraph<'a> {
    /// The first line among the lines given.
    first: usize,
    lead: &'a str,
    marker: &'a str,
    /// What the lines after the first start with.
    rest: String,
    texts: Vec<&'a str>,
    /// The column each line's text started at.
    starts: Vec<usize>,
}

enum Part<'a> {
    /// A line that stays as it is.
    Kept(usize),
    Filled(Paragraph<'a>),
}

impl Reflow<'_> {
    /// The lines broken again, and where the text at `at` is in them.
    pub fn lines(&self, lines: &[String], at: Option<Place>) -> (Vec<String>, Option<Place>) {
        let mut out = Vec::new();
        let mut place = None;
        for part in self.parts(lines) {
            match part {
                Part::Kept(line) => {
                    if let Some((_, col)) = at.filter(|at| at.0 == line) {
                        place = Some((out.len(), col));
                    }
                    out.push(lines[line].clone());
                }
                Part::Filled(paragraph) => {
                    let filled = self.fill(&paragraph);
                    let lines = paragraph.first..paragraph.first + paragraph.texts.len();
                    if let Some((line, col)) = at.filter(|at| lines.contains(&at.0)) {
                        let (line, col) = paragraph.follow(line - paragraph.first, col, &filled);
                        place = Some((out.len() + line, col));
                    }
                    out.extend(filled);
                }
            }
        }
        (out, place)
    }

    fn parts<'a>(&self, lines: &'a [String]) -> Vec<Part<'a>> {
        let mut parts: Vec<Part<'a>> = Vec::new();
        let mut fenced = false;
        for (index, line) in lines.iter().enumerate() {
            let parsed = self.parse(line);
            let start = parsed.lead.chars().count() + parsed.marker.chars().count();
            let fence = parsed.text.starts_with("```") || parsed.text.starts_with("~~~");
            if fence || fenced || stays(parsed.text) {
                fenced ^= fence;
                parts.push(Part::Kept(index));
                continue;
            }
            if let Some(Part::Filled(paragraph)) = parts.last_mut()
                && parsed.marker.is_empty()
                && (parsed.lead == paragraph.rest || parsed.lead == paragraph.lead)
            {
                paragraph.texts.push(parsed.text);
                paragraph.starts.push(start);
                continue;
            }
            let under = " ".repeat(self.cells(parsed.marker, self.cells(parsed.lead, 0)));
            parts.push(Part::Filled(Paragraph {
                first: index,
                lead: parsed.lead,
                marker: parsed.marker,
                rest: format!("{}{under}", parsed.lead),
                texts: vec![parsed.text],
                starts: vec![start],
            }));
        }
        parts
    }

    fn parse<'a>(&self, line: &'a str) -> Parsed<'a> {
        let line = line.trim_end();
        let blanks = |text: &str| text.len() - text.trim_start().len();
        let mut lead = blanks(line);
        if let Some(token) = self.comment.filter(|token| !token.is_empty())
            && let Some(after) = line[lead..].strip_prefix(token)
        {
            // `///` and `//!`, `##`, `;;;`: more of the token's last char.
            let last = token.chars().next_back().unwrap_or(' ');
            let more = after
                .chars()
                .take_while(|&c| c == last || c == '!')
                .map(char::len_utf8)
                .sum::<usize>();
            lead += token.len() + more;
            lead += blanks(&line[lead..]);
        }
        while let Some(after) = line[lead..].strip_prefix('>') {
            lead += 1 + blanks(after);
        }
        let marker = marker(&line[lead..]);
        Parsed {
            lead: &line[..lead],
            marker: &line[lead..lead + marker],
            text: &line[lead + marker..],
        }
    }

    /// The cells `text` takes from the cell `from`.
    fn cells(&self, text: &str, from: usize) -> usize {
        let tab = self.tab_width.max(1);
        let end = text.chars().fold(from, |col, c| match c {
            '\t' => col + tab - col % tab,
            c => col + width(c),
        });
        end - from
    }

    fn fill(&self, paragraph: &Paragraph<'_>) -> Vec<String> {
        let first = format!("{}{}", paragraph.lead, paragraph.marker);
        let mut lines = vec![first];
        let mut used = self.cells(&lines[0], 0);
        let mut empty = true;
        for (space, piece) in pieces(&joined(&paragraph.texts)) {
            let cells = self.cells(piece, 0);
            let space = usize::from(space && !empty);
            if !empty && used + space + cells > self.width {
                lines.push(paragraph.rest.clone());
                used = self.cells(&paragraph.rest, 0);
            } else if space == 1 {
                lines.last_mut().unwrap().push(' ');
                used += 1;
            }
            lines.last_mut().unwrap().push_str(piece);
            used += cells;
            empty = false;
        }
        lines
    }
}

impl Paragraph<'_> {
    /// Where the char at `col` of this paragraph's line `line` is in
    /// `filled`: the same one of the chars that are not blanks.
    fn follow(&self, line: usize, col: usize, filled: &[String]) -> Place {
        let solid = |c: &char| !c.is_whitespace();
        let before: usize = (self.texts[..line].iter())
            .map(|text| text.chars().filter(solid).count())
            .sum();
        let inside = col.saturating_sub(self.starts[line]);
        let mut nth = before + self.texts[line].chars().take(inside).filter(solid).count();
        let first = self.starts[0];
        let rest = self.rest.chars().count();
        let mut last = (0, 0);
        for (index, new) in filled.iter().enumerate() {
            let start = if index == 0 { first } else { rest };
            for (col, c) in new.chars().enumerate().skip(start) {
                if !solid(&c) {
                    continue;
                }
                last = (index, col);
                if nth == 0 {
                    return last;
                }
                nth -= 1;
            }
        }
        last
    }
}

/// The length of what starts a list item at the start of `text`, with
/// the blanks after it: 0 if nothing does.
fn marker(text: &str) -> usize {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let mark = match text.as_bytes() {
        [b'-' | b'*' | b'+', ..] => 1,
        bytes if (1..=9).contains(&digits) && matches!(bytes.get(digits), Some(b'.' | b')')) => {
            digits + 1
        }
        _ => return 0,
    };
    let after = &text[mark..];
    let blanks = after.len() - after.trim_start().len();
    match blanks {
        0 => 0,
        _ => mark + blanks,
    }
}

/// True for a line that is not text to fill: an empty one, one with no
/// letter and no digit, a heading, a row of a table.
fn stays(text: &str) -> bool {
    let heading = text.trim_start_matches('#');
    !text.chars().any(char::is_alphanumeric)
        || (heading.len() < text.len() && heading.starts_with(' '))
        || text.starts_with('|')
}

/// The texts of a paragraph's lines as one line, a space between two
/// where a line ended, but none between two chars a line can break
/// between.
fn joined(texts: &[&str]) -> String {
    let mut all = String::new();
    for text in texts {
        let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let (end, start) = (all.chars().next_back(), words.chars().next());
        let apart = match (end, start) {
            (Some(end), Some(start)) => !(breaks(end) && breaks(start)),
            _ => false,
        };
        if apart {
            all.push(' ');
        }
        all.push_str(&words);
    }
    all
}

/// The pieces of `text` that a line cannot break in, each with whether a
/// space is before it.
fn pieces(text: &str) -> Vec<(bool, &str)> {
    let mut pieces = Vec::new();
    for word in text.split(' ').filter(|word| !word.is_empty()) {
        let mut start = 0;
        let mut before: Option<char> = None;
        for (at, c) in word.char_indices() {
            let breakable = before.is_some_and(|before| {
                breaks(before) && breaks(c) && !CLOSING.contains(c) && !OPENING.contains(before)
            });
            if breakable {
                pieces.push((start == 0, &word[start..at]));
                start = at;
            }
            before = Some(c);
        }
        pieces.push((start == 0, &word[start..]));
    }
    pieces
}

/// Marks a line does not start with.
const CLOSING: &str = "，。、；：？！）」』】》〉〕｝…—～・ー々゛゜％";
/// Marks a line does not end with.
const OPENING: &str = "（「『【《〈〔｛";

/// True for a char that a line can break next to another like it with
/// no space between: those of Chinese and Japanese. Korean has spaces
/// between its words.
fn breaks(c: char) -> bool {
    wide(c) && !matches!(c as u32, 0x1100..=0x115F | 0xAC00..=0xD7A3)
}

/// True for a char two cells wide.
fn wide(c: char) -> bool {
    matches!(
        c as u32,
        0x1100..=0x115F
            | 0x2E80..=0x303E
            | 0x3041..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xA000..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1F64F
            | 0x1F900..=0x1F9FF
            | 0x20000..=0x3FFFD
    )
}

/// The cells a char takes, a tab apart.
fn width(c: char) -> usize {
    match c as u32 {
        0x0300..=0x036F | 0x200B..=0x200F | 0xFE00..=0xFE0F => 0,
        _ if wide(c) => 2,
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reflow(width: usize, comment: Option<&str>, text: &str) -> String {
        let lines: Vec<String> = text.lines().map(str::to_string).collect();
        let how = Reflow {
            width,
            tab_width: 4,
            comment,
        };
        how.lines(&lines, None).0.join("\n")
    }

    #[test]
    fn long_lines_break_and_short_ones_join() {
        let text = "one two three four five six seven eight nine ten eleven twelve \
                    thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty";
        assert_eq!(
            reflow(80, None, text),
            "one two three four five six seven eight nine ten eleven twelve thirteen fourteen\n\
             fifteen sixteen seventeen eighteen nineteen twenty"
        );
        assert_eq!(reflow(20, None, "aa bb\ncc   dd\n ee"), "aa bb cc dd\n ee");
        assert_eq!(reflow(7, None, "aa bb cc dd"), "aa bb\ncc dd");
        // Just as wide as a line may be.
        assert_eq!(reflow(5, None, "aa bb cc"), "aa bb\ncc");
        // A word wider than a line stays whole.
        assert_eq!(
            reflow(6, None, "a https://example.org/long b c"),
            "a\nhttps://example.org/long\nb c"
        );
    }

    #[test]
    fn empty_lines_stay_between_paragraphs() {
        assert_eq!(
            reflow(10, None, "aa bb cc dd\n\n\nee\nff\n"),
            "aa bb cc\ndd\n\n\nee ff"
        );
        // So do lines that are no text, and what is in a fence.
        let text = "Title\n=====\nsome text\nhere\n```\nlet a = 1;\nlet b = 2;\n```\nmore\ntext";
        assert_eq!(
            reflow(40, None, text),
            "Title\n=====\nsome text here\n```\nlet a = 1;\nlet b = 2;\n```\nmore text"
        );
        assert_eq!(
            reflow(40, None, "# A heading\nthen\ntext\n| a | b |\n| c | d |"),
            "# A heading\nthen text\n| a | b |\n| c | d |"
        );
    }

    #[test]
    fn the_start_of_the_lines_is_kept() {
        // Indentation.
        assert_eq!(
            reflow(12, None, "    aa bb cc dd\n    ee"),
            "    aa bb cc\n    dd ee"
        );
        assert_eq!(reflow(12, None, "\taa bb cc dd"), "\taa bb cc\n\tdd");
        // A line comment, and one for documentation.
        assert_eq!(
            reflow(12, Some("//"), "// aa bb cc dd\n// ee"),
            "// aa bb cc\n// dd ee"
        );
        assert_eq!(
            reflow(
                14,
                Some("//"),
                "  /// aa bb cc dd\n  /// ee\n  //! ff\n  //! gg"
            ),
            "  /// aa bb cc\n  /// dd ee\n  //! ff gg"
        );
        assert_eq!(
            reflow(9, Some("#"), "# aa bb cc\n#\n# dd"),
            "# aa bb\n# cc\n#\n# dd"
        );
        // Code after a comment is not the comment's.
        assert_eq!(
            reflow(
                40,
                Some("//"),
                "// aa\n// bb\nlet a = 1;\nlet b = 2;\n// cc"
            ),
            "// aa bb\nlet a = 1; let b = 2;\n// cc"
        );
        // Lines further in are a paragraph of their own.
        assert_eq!(
            reflow(40, Some("//"), "// aa\n// bb\n//     cc\n// dd"),
            "// aa bb\n//     cc\n// dd"
        );
        // A quote, and one in another.
        assert_eq!(
            reflow(10, None, "> aa bb cc\n> dd\n> > ee\n> > ff"),
            "> aa bb cc\n> dd\n> > ee ff"
        );
    }

    #[test]
    fn list_items_are_paragraphs() {
        assert_eq!(
            reflow(12, None, "- aa bb cc dd\n  ee\n- ff\n  - gg hh ii jj"),
            "- aa bb cc\n  dd ee\n- ff\n  - gg hh ii\n    jj"
        );
        assert_eq!(
            reflow(12, None, "1. aa bb cc dd\n10) ee ff gg hh\n* ii\njj"),
            "1. aa bb cc\n   dd\n10) ee ff gg\n    hh\n* ii jj"
        );
        assert_eq!(
            reflow(14, Some("//"), "// - aa bb cc dd\n//   ee\n// + ff"),
            "// - aa bb cc\n//   dd ee\n// + ff"
        );
        // Not items: no blank after the mark.
        assert_eq!(reflow(40, None, "-aa\n1.5 bb\n*cc*"), "-aa 1.5 bb *cc*");
    }

    #[test]
    fn chinese_breaks_between_chars() {
        // Two cells each: five to a line of ten.
        assert_eq!(reflow(10, None, "一二三四五六七八"), "一二三四五\n六七八");
        // Not before a mark that ends a clause, not after one that opens.
        assert_eq!(reflow(10, None, "一二三四五，六七"), "一二三四\n五，六七");
        assert_eq!(
            reflow(10, None, "一二三四（五六）七"),
            "一二三四\n（五六）七"
        );
        // Joined with no space, but for a word of another script.
        assert_eq!(reflow(40, None, "一二\n三四\nword\n五"), "一二三四 word 五");
        // Nor between a char of another script and one of these.
        assert_eq!(reflow(10, None, "一二abc三四五六"), "一二abc三\n四五六");
        // Korean breaks at its spaces.
        assert_eq!(reflow(8, None, "한국어 문장입니다"), "한국어\n문장입니다");
    }

    #[test]
    fn a_place_follows_its_text() {
        let how = Reflow {
            width: 9,
            tab_width: 4,
            comment: Some("//"),
        };
        let lines: Vec<String> = ["// aa bb cc", "// dd", "", "// ee"]
            .map(str::to_string)
            .to_vec();
        let at = |place| how.lines(&lines, Some(place));
        let (out, place) = at((0, 9));
        assert_eq!(out, ["// aa bb", "// cc dd", "", "// ee"]);
        // The first `c`.
        assert_eq!(place, Some((1, 3)));
        assert_eq!(at((0, 3)).1, Some((0, 3)));
        assert_eq!(at((1, 4)).1, Some((1, 7)));
        // In what the line starts with: the first of its text.
        assert_eq!(at((1, 0)).1, Some((1, 6)));
        // On a blank: the text after it.
        assert_eq!(at((0, 8)).1, Some((1, 3)));
        assert_eq!(at((2, 0)).1, Some((2, 0)));
        assert_eq!(at((3, 4)).1, Some((3, 4)));
    }
}
