//! A part of a diff as a patch of its own: one hunk of it, or a few of a
//! hunk's lines, for `git apply` to stage, unstage or throw away alone.

use std::ops::Range;

/// Which lines of a diff are chosen: a range of them, or some of them.
pub trait Chosen {
    fn has(&self, line: usize) -> bool;
}

impl Chosen for Range<usize> {
    fn has(&self, line: usize) -> bool {
        self.contains(&line)
    }
}

impl Chosen for &[usize] {
    fn has(&self, line: usize) -> bool {
        self.contains(&line)
    }
}

impl Chosen for Vec<usize> {
    fn has(&self, line: usize) -> bool {
        self.contains(&line)
    }
}

/// The patch that makes only the changes of `diff` on `lines`, counted
/// from 0 through the text of the diff. A changed line that is not among
/// them is left as it is: when the patch is to be applied as written,
/// what would have been added is left out and what would have been taken
/// away stays; when it is to be applied in `reverse`, the other way round.
/// `None` when no change is on those lines.
pub fn partial(diff: &str, lines: impl Chosen, reverse: bool) -> Option<String> {
    let all: Vec<&str> = diff.split('\n').collect();
    let mut out: Vec<String> = Vec::new();
    // The lines that say which file the hunks after them are of.
    let mut header: Vec<&str> = Vec::new();
    let mut header_written = false;
    // How far the patch has moved the lines after it, in this file.
    let mut moved: isize = 0;
    let mut at = 0;
    while at < all.len() {
        let line = all[at];
        let Some(hunk) = Header::parse(line) else {
            if line.starts_with("diff ") {
                header.clear();
                header_written = false;
                moved = 0;
            }
            header.push(line);
            at += 1;
            continue;
        };
        let end = body_end(&all, at + 1, &hunk);
        let part = part_of(&all[at + 1..end], at + 1, &lines, reverse);
        at = end;
        let Some(part) = part else { continue };
        if !header_written {
            out.extend(header.iter().map(|line| line.to_string()));
            header_written = true;
        }
        // One side is as the diff has it: the side the patch is applied
        // to. The other is that side, moved by the hunks before.
        let (old, new) = if reverse {
            let new = Side::new(hunk.new.start, hunk.new.count);
            (Side::at(new.first() as isize + moved, part.old), new)
        } else {
            let old = Side::new(hunk.old.start, hunk.old.count);
            (old, Side::at(old.first() as isize + moved, part.new))
        };
        moved += if reverse {
            part.old as isize - part.new as isize
        } else {
            part.new as isize - part.old as isize
        };
        out.push(format!(
            "@@ -{},{} +{},{} @@{}",
            old.start, old.count, new.start, new.count, hunk.rest
        ));
        out.extend(part.lines);
    }
    if out.is_empty() {
        return None;
    }
    let mut patch = out.join("\n");
    patch.push('\n');
    Some(patch)
}

/// The lines a hunk is of, on one side.
#[derive(Clone, Copy)]
struct Side {
    start: usize,
    count: usize,
}

impl Side {
    fn new(start: usize, count: usize) -> Side {
        Side { start, count }
    }

    /// The side whose first line is `first`. A side of no lines is
    /// written as the line before it.
    fn at(first: isize, count: usize) -> Side {
        let first = first.max(1) as usize;
        Side {
            start: if count == 0 { first - 1 } else { first },
            count,
        }
    }

    /// Its first line, or the line it would start at if it had one.
    fn first(self) -> usize {
        if self.count == 0 {
            self.start + 1
        } else {
            self.start
        }
    }
}

/// `@@ -1,2 +3,4 @@ fn main()`.
struct Header<'a> {
    old: Side,
    new: Side,
    /// What comes after the second `@@`.
    rest: &'a str,
}

impl<'a> Header<'a> {
    fn parse(line: &'a str) -> Option<Header<'a>> {
        let inner = line.strip_prefix("@@ -")?;
        let (ranges, rest) = inner.split_once(" @@")?;
        let (old, new) = ranges.split_once(" +")?;
        let side = |text: &str| {
            let (start, count) = match text.split_once(',') {
                Some((start, count)) => (start.parse().ok()?, count.parse().ok()?),
                None => (text.parse().ok()?, 1),
            };
            Some(Side { start, count })
        };
        Some(Header {
            old: side(old)?,
            new: side(new)?,
            rest,
        })
    }
}

/// Where the lines of the hunk that starts at `from` end: as many as its
/// header says, since a line taken away may itself look like a header.
fn body_end(all: &[&str], from: usize, hunk: &Header) -> usize {
    let (mut old, mut new) = (hunk.old.count, hunk.new.count);
    let mut at = from;
    while at < all.len() {
        match all[at].as_bytes().first() {
            // "\ No newline at end of file" is of the line before it.
            Some(b'\\') => {}
            Some(b'-') if old > 0 => old -= 1,
            Some(b'+') if new > 0 => new -= 1,
            // Some programs take the one space off an empty line.
            Some(b' ') | None if old > 0 && new > 0 => {
                old -= 1;
                new -= 1;
            }
            _ => break,
        }
        at += 1;
    }
    at
}

struct Part {
    lines: Vec<String>,
    old: usize,
    new: usize,
}

/// The lines of one hunk, with only the changes on `chosen` made; the
/// first of them is line `from` of the diff. `None` if none is chosen.
fn part_of(body: &[&str], from: usize, chosen: &impl Chosen, reverse: bool) -> Option<Part> {
    let mut part = Part {
        lines: Vec::new(),
        old: 0,
        new: 0,
    };
    let mut changes = false;
    // Whether the line before was kept, for the "\" line that may follow.
    let mut kept = false;
    for (index, line) in body.iter().enumerate() {
        let sign = line.as_bytes().first().copied().unwrap_or(b' ');
        let text = line.get(1..).unwrap_or_default();
        let chosen = chosen.has(from + index);
        // What is neither made nor undone is there on both sides, or on
        // neither: which, goes by the side the patch is applied to.
        let (stays, goes) = if reverse { (b'+', b'-') } else { (b'-', b'+') };
        let sign = match sign {
            b'\\' => {
                if kept {
                    part.lines.push(line.to_string());
                }
                continue;
            }
            b'+' | b'-' if chosen => sign,
            sign if sign == stays => b' ',
            sign if sign == goes => {
                kept = false;
                continue;
            }
            _ => b' ',
        };
        kept = true;
        match sign {
            b'+' => part.new += 1,
            b'-' => part.old += 1,
            _ => {
                part.old += 1;
                part.new += 1;
            }
        }
        changes |= sign != b' ';
        part.lines.push(format!("{}{text}", sign as char));
    }
    changes.then_some(part)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIFF: &str = "\
diff --git a/a.txt b/a.txt
index 1111111..2222222 100644
--- a/a.txt
+++ b/a.txt
@@ -1,4 +1,5 @@
 one
-two
+TWO
+two and a half
 three
 four
@@ -10,3 +11,2 @@ heading
 ten
-eleven
 twelve
";

    #[test]
    fn lines_not_one_after_another_are_chosen_alone() {
        // -two and +two and a half, not the +TWO between them: two is
        // taken out, and two and a half put in its place.
        let patch = partial(DIFF, vec![6, 8], false).unwrap();
        assert!(
            patch.ends_with("@@ -1,4 +1,4 @@\n one\n-two\n+two and a half\n three\n four\n"),
            "{patch}"
        );
    }

    #[test]
    fn a_whole_hunk_is_as_it_was() {
        let patch = partial(DIFF, 4..11, false).unwrap();
        assert_eq!(
            patch,
            "\
diff --git a/a.txt b/a.txt
index 1111111..2222222 100644
--- a/a.txt
+++ b/a.txt
@@ -1,4 +1,5 @@
 one
-two
+TWO
+two and a half
 three
 four
"
        );
        // Nothing chosen, nothing to do.
        assert_eq!(partial(DIFF, 0..4, false), None);
        assert_eq!(partial(DIFF, 5..6, false), None);
        assert_eq!(partial(DIFF, 40..50, true), None);
    }

    #[test]
    fn a_later_hunk_alone_starts_where_the_one_side_has_it() {
        // Applied as written, the lines are found where the old side has
        // them, the hunk before not being made.
        let patch = partial(DIFF, 11..15, false).unwrap();
        assert!(patch.contains("@@ -10,3 +10,2 @@ heading\n"), "{patch}");
        // In reverse, where the new side has them.
        let patch = partial(DIFF, 11..15, true).unwrap();
        assert!(patch.contains("@@ -11,3 +11,2 @@ heading\n"), "{patch}");
        // With the hunk before, as the diff has it.
        let patch = partial(DIFF, 0..20, false).unwrap();
        assert!(patch.contains("@@ -10,3 +11,2 @@ heading\n"), "{patch}");
        assert_eq!(patch, DIFF);
        assert_eq!(partial(DIFF, 0..20, true).unwrap(), DIFF);
    }

    #[test]
    fn lines_not_chosen_stay_as_they_are() {
        // Only "+two and a half": "two" is not taken away, "TWO" not added.
        let patch = partial(DIFF, 8..9, false).unwrap();
        assert!(
            patch.ends_with("@@ -1,4 +1,5 @@\n one\n two\n+two and a half\n three\n four\n"),
            "{patch}"
        );
        // To undo only that line, "TWO" is there and "two" is not.
        let patch = partial(DIFF, 8..9, true).unwrap();
        assert!(
            patch.ends_with("@@ -1,4 +1,5 @@\n one\n TWO\n+two and a half\n three\n four\n"),
            "{patch}"
        );
        // Only "-two".
        let patch = partial(DIFF, 6..7, false).unwrap();
        assert!(
            patch.ends_with("@@ -1,4 +1,3 @@\n one\n-two\n three\n four\n"),
            "{patch}"
        );
        // Only "+TWO".
        let patch = partial(DIFF, 7..8, false).unwrap();
        assert!(
            patch.ends_with("@@ -1,4 +1,5 @@\n one\n two\n+TWO\n three\n four\n"),
            "{patch}"
        );
        // The header of a hunk is no change, nor is a line that stays.
        assert_eq!(partial(DIFF, 4..6, false), None);
    }

    #[test]
    fn a_side_of_no_lines_is_the_line_before() {
        let diff = "\
--- a/a.txt
+++ b/a.txt
@@ -2,0 +3,2 @@
+new
+newer
@@ -8 +9,0 @@
-gone
";
        let patch = partial(diff, 4..5, false).unwrap();
        assert!(patch.ends_with("@@ -2,0 +3,1 @@\n+newer\n"), "{patch}");
        // The second hunk alone: nothing was added before it.
        let patch = partial(diff, 5..7, false).unwrap();
        assert!(patch.ends_with("@@ -8,1 +7,0 @@\n-gone\n"), "{patch}");
        // Both: the one line added moves the second.
        let patch = partial(diff, 4..7, false).unwrap();
        assert!(patch.contains("@@ -8,1 +8,0 @@\n-gone\n"), "{patch}");
    }

    #[test]
    fn the_note_of_no_newline_goes_with_its_line() {
        let diff = "\
--- a/a.txt
+++ b/a.txt
@@ -1,2 +1,3 @@
 one
-two
\\ No newline at end of file
+two
+three
";
        let whole = partial(diff, 0..9, false).unwrap();
        assert_eq!(whole, diff);
        // "+three" alone, undone: "-two" was never there, nor its note.
        let patch = partial(diff, 7..8, true).unwrap();
        assert!(
            patch.ends_with("@@ -1,2 +1,3 @@\n one\n two\n+three\n"),
            "{patch}"
        );
    }

    #[test]
    fn a_line_taken_away_that_looks_like_a_header_is_a_line() {
        let diff = "\
--- a/a.txt
+++ b/a.txt
@@ -1,3 +1,2 @@
 one
--- a/a.txt
 three
";
        let patch = partial(diff, 4..5, false).unwrap();
        assert_eq!(patch, diff);
    }

    #[test]
    fn each_file_of_a_diff_has_its_own_header() {
        let diff = "\
diff --git a/a.txt b/a.txt
--- a/a.txt
+++ b/a.txt
@@ -1 +1 @@
-a
+A
diff --git a/b.txt b/b.txt
--- a/b.txt
+++ b/b.txt
@@ -1 +1 @@
-b
+B
";
        let patch = partial(diff, 9..12, false).unwrap();
        assert_eq!(
            patch,
            "\
diff --git a/b.txt b/b.txt
--- a/b.txt
+++ b/b.txt
@@ -1,1 +1,1 @@
-b
+B
"
        );
    }
}
