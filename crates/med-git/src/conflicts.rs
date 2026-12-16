//! The blocks of a file with conflicts, as git leaves them in it, and
//! where each block's two sides are in the file as each side has it.

use similar::{Algorithm, DiffOp};
use std::ops::Range;

/// A block of conflicting lines: the lines are counted from 0 in the
/// text it is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    /// The `<<<<<<<` line.
    pub start: usize,
    /// The `|||||||` line, when the common ancestor is shown too (diff3).
    pub base: Option<usize>,
    /// The `=======` line.
    pub middle: usize,
    /// The `>>>>>>>` line.
    pub end: usize,
    /// What git wrote after `<<<<<<<` and `>>>>>>>`: `HEAD`, a commit.
    pub ours_label: String,
    pub theirs_label: String,
    /// Where our side's lines are in our file, and theirs in theirs, when
    /// [`conflict_places`] found them.
    pub ours: Option<Range<usize>>,
    pub theirs: Option<Range<usize>>,
}

impl Conflict {
    /// Our side's lines in the text.
    pub fn ours_lines(&self) -> Range<usize> {
        self.start + 1..self.base.unwrap_or(self.middle)
    }

    /// Theirs.
    pub fn theirs_lines(&self) -> Range<usize> {
        self.middle + 1..self.end
    }
}

/// The text after a marker of seven `mark`s at the start of a line, if
/// the line is one: nothing or a space must follow the marks.
fn marker(line: &str, mark: char) -> Option<&str> {
    let line = line.strip_suffix('\r').unwrap_or(line);
    let rest = line.strip_prefix(&mark.to_string().repeat(7) as &str)?;
    match rest.strip_prefix(' ') {
        Some(label) => Some(label),
        None => rest.is_empty().then_some(""),
    }
}

/// The blocks of conflicting lines in `text`, in order. A block that is
/// not closed is none.
pub fn conflicts(text: &str) -> Vec<Conflict> {
    let mut found = Vec::new();
    let mut open: Option<Conflict> = None;
    for (n, line) in text.lines().enumerate() {
        if let Some(label) = marker(line, '<') {
            // Another opens: the one before was never closed.
            open = Some(Conflict {
                start: n,
                base: None,
                middle: usize::MAX,
                end: usize::MAX,
                ours_label: label.to_string(),
                theirs_label: String::new(),
                ours: None,
                theirs: None,
            });
            continue;
        }
        let Some(block) = open.as_mut() else {
            continue;
        };
        if block.middle == usize::MAX {
            if block.base.is_none() && marker(line, '|').is_some() {
                block.base = Some(n);
            } else if marker(line, '=').is_some() {
                block.middle = n;
            }
        } else if let Some(label) = marker(line, '>') {
            block.end = n;
            block.theirs_label = label.to_string();
            found.extend(open.take());
        }
    }
    found
}

/// `text` as one side has it, every block taken as that side has it.
struct Taken<'a> {
    lines: Vec<&'a str>,
    /// Where each block's side is among them.
    blocks: Vec<Range<usize>>,
    /// For each line of `text`, the line among them it is, or for a line
    /// of a block that is not of this side (a marker, the other side),
    /// the first of the block's.
    of_line: Vec<usize>,
}

type Side = fn(&Conflict) -> Range<usize>;

fn take_side<'a>(lines: &[&'a str], blocks: &[Conflict], side: Side) -> Taken<'a> {
    let mut taken = Taken {
        lines: Vec::with_capacity(lines.len()),
        blocks: Vec::with_capacity(blocks.len()),
        of_line: Vec::with_capacity(lines.len()),
    };
    let mut from = 0;
    let keep = |taken: &mut Taken<'a>, range: Range<usize>| {
        for line in &lines[range] {
            taken.of_line.push(taken.lines.len());
            taken.lines.push(line);
        }
    };
    for block in blocks {
        keep(&mut taken, from..block.start);
        let start = taken.lines.len();
        let own = side(block);
        for n in block.start..=block.end {
            let offset = if own.contains(&n) { n - own.start } else { 0 };
            taken.of_line.push(start + offset);
        }
        taken.lines.extend(&lines[own]);
        taken.blocks.push(start..taken.lines.len());
        from = block.end + 1;
    }
    keep(&mut taken, from.min(lines.len())..lines.len());
    taken
}

/// `text` made one side's, and compared line by line with that side's
/// file: what is compared, and how.
fn compare<'a>(
    lines: &[&'a str],
    blocks: &[Conflict],
    side: Side,
    file: &str,
) -> (Taken<'a>, Vec<DiffOp>) {
    let taken = take_side(lines, blocks, side);
    let file: Vec<&str> = file.lines().collect();
    let ops = similar::capture_diff_slices(Algorithm::Myers, &taken.lines, &file);
    (taken, ops)
}

const SIDES: [Side; 2] = [Conflict::ours_lines, Conflict::theirs_lines];

/// The blocks of `text`, with where each side of each is in `ours` and
/// `theirs`, the file as each side has it (`:2:` and `:3:`).
///
/// Between the blocks `text` is neither side: it has what merged without
/// a conflict from both. So the text is made one side's, every block
/// taken as that side has it, and that is compared line by line with the
/// side's file.
pub fn conflict_places(text: &str, ours: &str, theirs: &str) -> Vec<Conflict> {
    let mut blocks = conflicts(text);
    let lines: Vec<&str> = text.lines().collect();
    for (side, file) in [ours, theirs].into_iter().enumerate() {
        let (taken, ops) = compare(&lines, &blocks, SIDES[side], file);
        for (block, range) in blocks.iter_mut().zip(taken.blocks) {
            let start = place(&ops, range.start);
            let end = place(&ops, range.end).max(start);
            let found = Some(start..end);
            match side {
                0 => block.ours = found,
                _ => block.theirs = found,
            }
        }
    }
    blocks
}

/// For each line of `text`, the line of `ours` and of `theirs` to show
/// beside it: the same line, past what either side changed without a
/// conflict; in a block, the line of that side's part, or its first.
pub fn conflict_lines(text: &str, ours: &str, theirs: &str) -> [Vec<usize>; 2] {
    let blocks = conflicts(text);
    let lines: Vec<&str> = text.lines().collect();
    let side = |side: usize, file: &str| {
        let (taken, ops) = compare(&lines, &blocks, SIDES[side], file);
        let last = file.lines().count().saturating_sub(1);
        taken
            .of_line
            .iter()
            .map(|&at| place(&ops, at).min(last))
            .collect()
    };
    [side(0, ours), side(1, theirs)]
}

/// Where the place before line `old` of the old lines is in the new.
fn place(ops: &[DiffOp], old: usize) -> usize {
    let mut last = 0;
    for op in ops {
        let olds = op.old_range();
        let news = op.new_range();
        if olds.contains(&old) {
            return match op {
                DiffOp::Equal { .. } => news.start + (old - olds.start),
                // Gone from the new, or other there: as far in as there
                // are new lines for it.
                _ => news.start + (old - olds.start).min(news.len()),
            };
        }
        last = news.end;
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str, range: &Option<Range<usize>>) -> Vec<String> {
        let range = range.clone().expect("found");
        text.lines().collect::<Vec<_>>()[range]
            .iter()
            .map(|line| line.to_string())
            .collect()
    }

    #[test]
    fn finds_the_blocks_and_their_markers() {
        let text = "a\n<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> feature\nb\n\
                    <<<<<<< HEAD\n=======\nonly theirs\n>>>>>>> feature\n";
        let found = conflicts(text);
        assert_eq!(found.len(), 2);
        let first = &found[0];
        assert_eq!(
            (first.start, first.base, first.middle, first.end),
            (1, None, 3, 5)
        );
        assert_eq!(first.ours_label, "HEAD");
        assert_eq!(first.theirs_label, "feature");
        assert_eq!(first.ours_lines(), 2..3);
        assert_eq!(first.theirs_lines(), 4..5);
        assert_eq!(found[1].ours_lines(), 8..8);
        assert_eq!(found[1].theirs_lines(), 9..10);
    }

    #[test]
    fn a_diff3_block_has_the_ancestor_between() {
        let text =
            "<<<<<<< HEAD\nours\n||||||| base\nold\n=======\ntheirs\n>>>>>>> abc1234 (them)\n";
        let found = conflicts(text);
        assert_eq!(found[0].base, Some(2));
        assert_eq!(found[0].ours_lines(), 1..2);
        assert_eq!(found[0].theirs_lines(), 5..6);
        assert_eq!(found[0].theirs_label, "abc1234 (them)");
    }

    #[test]
    fn what_only_looks_like_a_marker_is_none() {
        // Eight marks, a word right after them, a block never closed.
        let text = "<<<<<<<< no\n<<<<<<<x\n=======\n<<<<<<< HEAD\nours\n=======\n";
        assert_eq!(conflicts(text), []);
        // Lines with CR at their ends.
        let text = "<<<<<<< HEAD\r\nours\r\n=======\r\ntheirs\r\n>>>>>>> them\r\n";
        assert_eq!(conflicts(text)[0].theirs_label, "them");
    }

    #[test]
    fn finds_each_side_in_its_file_past_what_merged_cleanly() {
        // Theirs changed the first line, which merged; both changed the
        // fourth.
        let ours = "one\ntwo\nthree\nfour ours\nfive\n";
        let theirs = "ONE\ntwo\nthree\nfour theirs\nfour more\nfive\n";
        let text = "ONE\ntwo\nthree\n<<<<<<< HEAD\nfour ours\n=======\nfour theirs\nfour more\n>>>>>>> them\nfive\n";
        let found = conflict_places(text, ours, theirs);
        assert_eq!(found[0].ours, Some(3..4));
        assert_eq!(found[0].theirs, Some(3..5));
        assert_eq!(lines(ours, &found[0].ours), ["four ours"]);
        assert_eq!(
            lines(theirs, &found[0].theirs),
            ["four theirs", "four more"]
        );
    }

    #[test]
    fn a_side_with_no_lines_is_a_place_between_two() {
        let ours = "a\nb\n";
        let theirs = "a\nadded\nb\n";
        let text = "a\n<<<<<<< HEAD\n=======\nadded\n>>>>>>> them\nb\n";
        let found = conflict_places(text, ours, theirs);
        assert_eq!(found[0].ours, Some(1..1));
        assert_eq!(found[0].theirs, Some(1..2));
    }

    #[test]
    fn a_block_settled_is_gone_and_the_others_still_found() {
        let ours = "x ours\nmid\n說明 ours\n";
        let theirs = "x theirs\nmid\n說明 theirs\n";
        let text = "x theirs\nmid\n<<<<<<< HEAD\n說明 ours\n=======\n說明 theirs\n>>>>>>> them\n";
        let found = conflict_places(text, ours, theirs);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].start, 2);
        assert_eq!(lines(ours, &found[0].ours), ["說明 ours"]);
        assert_eq!(lines(theirs, &found[0].theirs), ["說明 theirs"]);
    }

    #[test]
    fn every_line_has_its_line_in_each_side_past_clean_changes() {
        // Theirs put two lines in at the top, ours took one out below.
        let ours = "a\nb\nours\nc\n";
        let theirs = "new 1\nnew 2\na\nb\ntheirs\nc\nd\n";
        let text = "new 1\nnew 2\na\nb\n<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> them\nc\n";
        let [o, t] = conflict_lines(text, ours, theirs);
        // new 1, new 2: not in ours, at its top.
        assert_eq!(o, [0, 0, 0, 1, 2, 2, 2, 2, 2, 3]);
        assert_eq!(t, [0, 1, 2, 3, 4, 4, 4, 4, 4, 5]);
        // The lines of a side's own part go line by line.
        let text = "<<<<<<< HEAD\no1\no2\n=======\nt1\n>>>>>>> them\n";
        let [o, t] = conflict_lines(text, "o1\no2\n", "t1\n");
        assert_eq!(o, [0, 0, 1, 0, 0, 0]);
        assert_eq!(t, [0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn diff3_sides_are_found_without_the_ancestor() {
        let ours = "a\nours\nb\n";
        let theirs = "a\ntheirs\nb\n";
        let text = "a\n<<<<<<< HEAD\nours\n||||||| base\nold\n=======\ntheirs\n>>>>>>> them\nb\n";
        let found = conflict_places(text, ours, theirs);
        assert_eq!(found[0].ours, Some(1..2));
        assert_eq!(found[0].theirs, Some(1..2));
    }
}
