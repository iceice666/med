//! The lines of a file that are not as they were at HEAD, for the marks
//! beside them: what was added, changed or taken out.

use similar::{Algorithm, DiffTag};
use std::ops::Range;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HunkKind {
    Added,
    Modified,
    Deleted,
}

/// Lines that differ from the text a file had, numbered as in the text it
/// has now. Deleted lines are none of those: `lines` is empty and starts
/// at the line that the deleted ones were before. `old` is the lines they
/// were in the text it had: none for added ones.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub kind: HunkKind,
    pub lines: Range<usize>,
    pub old: Range<usize>,
}

/// The text `file` has at HEAD in the repository it is in. `None` where
/// there is none to compare with: not in a repository, not committed, no
/// commit yet, or not text.
pub fn committed_text(file: &Path) -> Option<String> {
    let dir = file.parent()?;
    let name = file.file_name()?.to_str()?;
    // `./` is from the directory git runs in: no need to know where the
    // repository's top is, which may be the same place by another path.
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["--no-pager", "show", &format!("HEAD:./{name}")])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() || out.stdout.contains(&0) {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

/// What of a line was changed into another: the chars of each that are
/// not in the other, as ranges. Words, blanks and each other char are
/// compared as wholes, so that a change is shown as the words it took.
pub fn word_changes(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let (old_words, new_words) = (words(old), words(new));
    let texts = |words: &[Range<usize>], text: &str| -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        words
            .iter()
            .map(|word| chars[word.clone()].iter().collect())
            .collect()
    };
    let (old_texts, new_texts) = (texts(&old_words, old), texts(&new_words, new));
    let mut changed = (Vec::new(), Vec::new());
    let ops = similar::capture_diff_slices(Algorithm::Myers, &old_texts, &new_texts);
    for op in ops {
        let (tag, olds, news) = op.as_tag_tuple();
        if tag == DiffTag::Equal {
            continue;
        }
        let chars = |words: &[Range<usize>], range: Range<usize>| {
            (!range.is_empty()).then(|| words[range.start].start..words[range.end - 1].end)
        };
        changed.0.extend(chars(&old_words, olds));
        changed.1.extend(chars(&new_words, news));
    }
    changed
}

/// A line's words, the blanks between them, and its other chars one by
/// one, as ranges of chars.
fn words(line: &str) -> Vec<Range<usize>> {
    #[derive(PartialEq)]
    enum Kind {
        Word,
        Blank,
        Other,
    }
    let kind = |c: char| {
        if c.is_alphanumeric() || c == '_' {
            Kind::Word
        } else if c.is_whitespace() {
            Kind::Blank
        } else {
            Kind::Other
        }
    };
    let mut found: Vec<Range<usize>> = Vec::new();
    let mut last = None;
    for (at, c) in line.chars().enumerate() {
        let now = kind(c);
        match found.last_mut() {
            Some(word) if now != Kind::Other && last.as_ref() == Some(&now) => word.end = at + 1,
            _ => found.push(at..at + 1),
        }
        last = Some(now);
    }
    found
}

/// How `text` differs from `base`, line by line, the first lines first.
/// Line endings are not compared, nor whether the last line has one. Past
/// `deadline` the diff is cruder, but is still a diff.
pub fn line_hunks(base: &str, text: &str, deadline: Option<Instant>) -> Vec<Hunk> {
    let old: Vec<&str> = base.lines().collect();
    let new: Vec<&str> = text.lines().collect();
    let ops = similar::capture_diff_slices_deadline(Algorithm::Myers, &old, &new, deadline);
    let mut hunks: Vec<Hunk> = Vec::new();
    for op in ops {
        let (tag, old, lines) = op.as_tag_tuple();
        let kind = match tag {
            DiffTag::Equal => continue,
            DiffTag::Insert => HunkKind::Added,
            DiffTag::Delete => HunkKind::Deleted,
            DiffTag::Replace => HunkKind::Modified,
        };
        // Lines taken out where others go in: those were changed.
        if let Some(last) = hunks.last_mut()
            && last.kind == HunkKind::Deleted
            && kind == HunkKind::Added
            && last.lines.start == lines.start
        {
            *last = Hunk {
                kind: HunkKind::Modified,
                lines,
                old: last.old.start..old.end.max(last.old.end),
            };
            continue;
        }
        hunks.push(Hunk { kind, lines, old });
    }
    hunks
}

#[cfg(test)]
mod tests {
    use super::*;
    use HunkKind::*;

    #[test]
    fn a_changed_line_says_which_words_changed() {
        let changes = |old: &str, new: &str| {
            let (olds, news) = word_changes(old, new);
            let pairs = |ranges: Vec<Range<usize>>| -> Vec<(usize, usize)> {
                ranges
                    .into_iter()
                    .map(|range| (range.start, range.end))
                    .collect()
            };
            (pairs(olds), pairs(news))
        };
        // A word in place of another; the rest is the same.
        assert_eq!(
            changes("let total = sum(a);", "let count = sum(a);"),
            (vec![(4, 9)], vec![(4, 9)])
        );
        // Added at the end. In chars, not cells: 中文 is two of them.
        assert_eq!(changes("call(a)", "call(a, 中文)"), (vec![], vec![(6, 10)]));
        // Taken out.
        assert_eq!(changes("a b c", "a c"), (vec![(2, 4)], vec![]));
        assert_eq!(changes("same", "same"), (vec![], vec![]));
    }

    fn hunks(base: &str, text: &str) -> Vec<(HunkKind, Range<usize>)> {
        line_hunks(base, text, None)
            .into_iter()
            .map(|h| (h.kind, h.lines))
            .collect()
    }

    #[test]
    fn the_same_text_has_none() {
        assert_eq!(hunks("a\nb\n", "a\nb\n"), []);
        assert_eq!(hunks("", ""), []);
    }

    #[test]
    fn added_lines() {
        assert_eq!(hunks("a\nb\n", "x\na\nb\n"), [(Added, 0..1)]);
        assert_eq!(hunks("a\nb\n", "a\nx\ny\nb\n"), [(Added, 1..3)]);
        assert_eq!(hunks("a\nb\n", "a\nb\nx\n"), [(Added, 2..3)]);
        assert_eq!(hunks("", "a\nb\n"), [(Added, 0..2)]);
    }

    #[test]
    fn changed_lines() {
        assert_eq!(hunks("a\nb\nc\n", "a\nB\nc\n"), [(Modified, 1..2)]);
        assert_eq!(
            hunks("a\nb\nc\n", "A\nb\nC\n"),
            [(Modified, 0..1), (Modified, 2..3)]
        );
        // More lines in place of fewer, or fewer of more: changed, all.
        assert_eq!(hunks("a\nb\nc\n", "a\nx\ny\nc\n"), [(Modified, 1..3)]);
        assert_eq!(hunks("a\nb\nc\nd\n", "a\nx\nd\n"), [(Modified, 1..2)]);
    }

    #[test]
    fn deleted_lines() {
        assert_eq!(hunks("a\nb\nc\n", "b\nc\n"), [(Deleted, 0..0)]);
        assert_eq!(hunks("a\nb\nc\n", "a\nc\n"), [(Deleted, 1..1)]);
        assert_eq!(hunks("a\nb\nc\n", "a\nb\n"), [(Deleted, 2..2)]);
        assert_eq!(hunks("a\nb\n", ""), [(Deleted, 0..0)]);
    }

    #[test]
    fn a_hunk_knows_the_lines_it_was() {
        let old = |base: &str, text: &str| -> Vec<(usize, usize)> {
            let hunks = line_hunks(base, text, None);
            hunks
                .into_iter()
                .map(|h| (h.old.start, h.old.end))
                .collect()
        };
        assert_eq!(old("a\nb\nc\nd\n", "a\nx\nd\n"), [(1, 3)]);
        assert_eq!(old("a\nb\nc\n", "a\nc\n"), [(1, 2)]);
        assert_eq!(old("a\nc\n", "a\nb\nc\n"), [(1, 1)]);
        assert_eq!(old("a\nb\nc\n", "A\nb\nC\n"), [(0, 1), (2, 3)]);
    }

    #[test]
    fn line_endings_are_not_changes() {
        assert_eq!(hunks("a\r\nb\r\n", "a\nb\n"), []);
        assert_eq!(hunks("a\nb", "a\nb\n"), []);
        assert_eq!(hunks("a\nb\n", "a\nb"), []);
    }
}
