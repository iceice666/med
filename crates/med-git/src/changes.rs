//! A file's changes from HEAD as one diff, and for each changed line of it
//! whether it is staged: where it is in the diff of what is staged, or in
//! the diff of what is not, for `git apply` to take it out of the index or
//! to put it in.
//!
//! The diff of what is not staged has the lines of the file on disk on its
//! new side, as the whole diff does; the diff of what is staged has those
//! of HEAD on its old side, as the whole diff does. A line taken out is
//! staged if the staged diff takes it out, and else is taken out by the
//! other, at the line it is in the index. A line put in is not staged if
//! the other diff puts it in, and else is put in by the staged diff.

use std::collections::{HashMap, HashSet};

/// Whether a hunk's changes are staged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Staged {
    Yes,
    No,
    Partly,
}

/// Where a changed line of the whole diff is: in the staged diff, or in
/// the one of what is not staged, and the lines of that diff that go with
/// it, counted from 0 through its text. Those are the line itself and the
/// lines of its run of changes that the whole diff does not show: a line
/// staged and then changed again on disk is one of those.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub staged: bool,
    pub lines: Vec<usize>,
}

/// A hunk of the whole diff: its lines, from its `@@` line up to but not
/// `to`; whether its changes are staged; and the lines of the diff of what
/// is not staged that stage it all, and those of the staged diff that
/// unstage it all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeHunk {
    pub from: usize,
    pub to: usize,
    pub staged: Staged,
    pub stage: Vec<usize>,
    pub unstage: Vec<usize>,
}

/// A file's three diffs, and how the lines of the first are in the others.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// From HEAD to the file on disk.
    pub diff: String,
    /// From HEAD to the index.
    pub staged: String,
    /// From the index to the file on disk.
    pub unstaged: String,
    /// For each line of `diff` that is a change, counted from 0.
    pub lines: Vec<(usize, Place)>,
    pub hunks: Vec<ChangeHunk>,
}

impl Changes {
    pub fn new(diff: String, staged: String, unstaged: String) -> Changes {
        let (lines, hunks) = places(&diff, &staged, &unstaged);
        Changes {
            diff,
            staged,
            unstaged,
            lines,
            hunks,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Same,
    Removed,
    Added,
}

/// A hunk of a diff, as numbers: its lines on each side, and those of
/// its lines that are in both.
struct Hunk {
    old_first: usize,
    old_count: usize,
    new_first: usize,
    new_count: usize,
    same: Vec<(usize, usize)>,
}

/// A diff, read: what each line is, and where.
#[derive(Default)]
struct Read {
    /// For each line of the text: what it is, and its number on each side.
    lines: Vec<Option<(Kind, usize, usize)>>,
    hunks: Vec<Hunk>,
    removed: HashMap<usize, usize>,
    added: HashMap<usize, usize>,
    /// Which run of changes each changed line is in.
    run_of: HashMap<usize, usize>,
    runs: Vec<Vec<usize>>,
    /// Where each hunk starts, and where it ends.
    spans: Vec<(usize, usize)>,
}

/// `@@ -1,2 +3,4 @@`: the first line of each side, and how many.
fn header(line: &str) -> Option<(usize, usize, usize, usize)> {
    let inner = line.strip_prefix("@@ -")?;
    let (ranges, _) = inner.split_once(" @@")?;
    let (old, new) = ranges.split_once(" +")?;
    let side = |text: &str| -> Option<(usize, usize)> {
        let (start, count) = match text.split_once(',') {
            Some((start, count)) => (start.parse().ok()?, count.parse().ok()?),
            None => (text.parse().ok()?, 1),
        };
        // A side of no lines is written as the line before it.
        Some((if count == 0 { start + 1 } else { start }, count))
    };
    let (old_first, old_count) = side(old)?;
    let (new_first, new_count) = side(new)?;
    Some((old_first, old_count, new_first, new_count))
}

fn read(diff: &str) -> Read {
    let mut read = Read::default();
    let all: Vec<&str> = diff.split('\n').collect();
    let (mut old, mut new) = (0, 0);
    let mut in_hunk = false;
    let mut run: Option<usize> = None;
    for (at, line) in all.iter().enumerate() {
        if let Some((old_first, old_count, new_first, new_count)) = header(line) {
            if let Some(span) = read.spans.last_mut()
                && span.1 == usize::MAX
            {
                span.1 = at;
            }
            read.spans.push((at, usize::MAX));
            read.hunks.push(Hunk {
                old_first,
                old_count,
                new_first,
                new_count,
                same: Vec::new(),
            });
            (old, new, in_hunk, run) = (old_first, new_first, true, None);
            read.lines.push(None);
            continue;
        }
        if line.starts_with("diff ") {
            if let Some(span) = read.spans.last_mut()
                && span.1 == usize::MAX
            {
                span.1 = at;
            }
            in_hunk = false;
        }
        let kind = match line.chars().next() {
            _ if !in_hunk => None,
            Some('-') => Some(Kind::Removed),
            Some('+') => Some(Kind::Added),
            Some(' ') => Some(Kind::Same),
            _ => None,
        };
        let Some(kind) = kind else {
            // "\ No newline at end of file" is no line of either side, and
            // does not part a run.
            if !line.starts_with('\\') {
                run = None;
            }
            read.lines.push(None);
            continue;
        };
        read.lines.push(Some((kind, old, new)));
        match kind {
            Kind::Same => {
                read.hunks
                    .last_mut()
                    .expect("in a hunk")
                    .same
                    .push((old, new));
                (old, new, run) = (old + 1, new + 1, None);
            }
            Kind::Removed | Kind::Added => {
                if kind == Kind::Removed {
                    read.removed.insert(old, at);
                    old += 1;
                } else {
                    read.added.insert(new, at);
                    new += 1;
                }
                let id = *run.get_or_insert_with(|| {
                    read.runs.push(Vec::new());
                    read.runs.len() - 1
                });
                read.runs[id].push(at);
                read.run_of.insert(at, id);
            }
        }
    }
    if let Some(span) = read.spans.last_mut()
        && span.1 == usize::MAX
    {
        span.1 = all.len();
    }
    read
}

impl Read {
    /// The line on the new side that is `line` on the old side, or nil
    /// for one the diff takes out.
    fn old_to_new(&self, line: usize) -> Option<usize> {
        let mut moved: isize = 0;
        for hunk in &self.hunks {
            if line < hunk.old_first {
                break;
            }
            if line < hunk.old_first + hunk.old_count {
                return hunk.same.iter().find(|s| s.0 == line).map(|s| s.1);
            }
            moved += hunk.new_count as isize - hunk.old_count as isize;
        }
        Some((line as isize + moved) as usize)
    }

    /// The line on the old side that is `line` on the new side, or nil
    /// for one the diff puts in.
    fn new_to_old(&self, line: usize) -> Option<usize> {
        let mut moved: isize = 0;
        for hunk in &self.hunks {
            if line < hunk.new_first {
                break;
            }
            if line < hunk.new_first + hunk.new_count {
                return hunk.same.iter().find(|s| s.1 == line).map(|s| s.0);
            }
            moved += hunk.old_count as isize - hunk.new_count as isize;
        }
        Some((line as isize + moved) as usize)
    }
}

/// Where each changed line of `diff` is, and its hunks.
fn places(diff: &str, staged: &str, unstaged: &str) -> (Vec<(usize, Place)>, Vec<ChangeHunk>) {
    let (whole, staged, unstaged) = (read(diff), read(staged), read(unstaged));
    // Each changed line's own line, in one diff or the other.
    let mut found: Vec<(usize, bool, usize)> = Vec::new();
    for (at, line) in whole.lines.iter().enumerate() {
        let place = match *line {
            Some((Kind::Removed, old, _)) => staged
                .removed
                .get(&old)
                .map(|&line| (true, line))
                .or_else(|| {
                    let index = staged.old_to_new(old)?;
                    unstaged.removed.get(&index).map(|&line| (false, line))
                }),
            Some((Kind::Added, _, new)) => unstaged
                .added
                .get(&new)
                .map(|&line| (false, line))
                .or_else(|| {
                    let index = unstaged.new_to_old(new)?;
                    staged.added.get(&index).map(|&line| (true, line))
                }),
            _ => None,
        };
        if let Some((is_staged, line)) = place {
            found.push((at, is_staged, line));
        }
    }
    let shown = |is_staged: bool| -> HashSet<usize> {
        found
            .iter()
            .filter(|f| f.1 == is_staged)
            .map(|f| f.2)
            .collect()
    };
    let (shown_staged, shown_unstaged) = (shown(true), shown(false));
    let lines: Vec<(usize, Place)> = found
        .iter()
        .map(|&(at, is_staged, line)| {
            let (read, shown) = if is_staged {
                (&staged, &shown_staged)
            } else {
                (&unstaged, &shown_unstaged)
            };
            let mut lines = vec![line];
            if let Some(&run) = read.run_of.get(&line) {
                lines.extend(read.runs[run].iter().filter(|l| !shown.contains(l)));
            }
            lines.sort_unstable();
            lines.dedup();
            (
                at,
                Place {
                    staged: is_staged,
                    lines,
                },
            )
        })
        .collect();

    let hunks = whole
        .spans
        .iter()
        .map(|&(from, to)| {
            let mine: Vec<&Place> = lines
                .iter()
                .filter(|(at, _)| (from..to).contains(at))
                .map(|(_, place)| place)
                .collect();
            let gather = |is_staged: bool| -> Vec<usize> {
                let mut all: Vec<usize> = mine
                    .iter()
                    .filter(|p| p.staged == is_staged)
                    .flat_map(|p| p.lines.iter().copied())
                    .collect();
                all.sort_unstable();
                all.dedup();
                all
            };
            let (unstage, stage) = (gather(true), gather(false));
            let state = match (unstage.is_empty(), stage.is_empty()) {
                (false, true) => Staged::Yes,
                (true, _) => Staged::No,
                (false, false) => Staged::Partly,
            };
            ChangeHunk {
                from,
                to,
                staged: state,
                stage,
                unstage,
            }
        })
        .collect();
    (lines, hunks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use similar::TextDiff;

    /// A diff of two texts as git writes it, without its header lines.
    fn diff(old: &str, new: &str) -> String {
        if old == new {
            return String::new();
        }
        TextDiff::from_lines(old, new)
            .unified_diff()
            .context_radius(3)
            .header("a/f", "b/f")
            .to_string()
    }

    fn changes(head: &str, index: &str, disk: &str) -> Changes {
        Changes::new(diff(head, disk), diff(head, index), diff(index, disk))
    }

    /// Each changed line of the whole diff: its text, staged or not, and
    /// the texts of the lines that go with it.
    fn said(changes: &Changes) -> Vec<(String, bool, Vec<String>)> {
        let text = |diff: &str, line: usize| diff.split('\n').nth(line).unwrap().to_string();
        changes
            .lines
            .iter()
            .map(|(at, place)| {
                let other = if place.staged {
                    &changes.staged
                } else {
                    &changes.unstaged
                };
                (
                    text(&changes.diff, *at),
                    place.staged,
                    place.lines.iter().map(|&l| text(other, l)).collect(),
                )
            })
            .collect()
    }

    fn one(line: &str, staged: bool, with: &[&str]) -> (String, bool, Vec<String>) {
        (
            line.to_string(),
            staged,
            with.iter().map(|l| l.to_string()).collect(),
        )
    }

    fn states(changes: &Changes) -> Vec<Staged> {
        changes.hunks.iter().map(|h| h.staged).collect()
    }

    const HEAD: &str = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\nm\nn\no\n";

    #[test]
    fn all_staged_or_none() {
        let disk = HEAD.replace("b\n", "two\n");
        let staged = changes(HEAD, &disk, &disk);
        assert_eq!(
            said(&staged),
            [one("-b", true, &["-b"]), one("+two", true, &["+two"])]
        );
        assert_eq!(states(&staged), [Staged::Yes]);
        assert!(staged.hunks[0].stage.is_empty());
        let not = changes(HEAD, HEAD, &disk);
        assert_eq!(
            said(&not),
            [one("-b", false, &["-b"]), one("+two", false, &["+two"])]
        );
        assert_eq!(states(&not), [Staged::No]);
        assert!(not.hunks[0].unstage.is_empty());
    }

    #[test]
    fn one_hunk_part_staged() {
        let index = HEAD.replace("b\n", "two\n");
        let disk = index.replace("d\n", "four\n");
        let c = changes(HEAD, &index, &disk);
        assert_eq!(
            said(&c),
            [
                one("-b", true, &["-b"]),
                one("+two", true, &["+two"]),
                one("-d", false, &["-d"]),
                one("+four", false, &["+four"]),
            ]
        );
        assert_eq!(states(&c), [Staged::Partly]);
        let text = |diff: &str, lines: &[usize]| -> Vec<String> {
            lines
                .iter()
                .map(|&l| diff.split('\n').nth(l).unwrap().to_string())
                .collect()
        };
        assert_eq!(text(&c.unstaged, &c.hunks[0].stage), ["-d", "+four"]);
        assert_eq!(text(&c.staged, &c.hunks[0].unstage), ["-b", "+two"]);
    }

    #[test]
    fn hunks_apart_each_their_own() {
        let index = HEAD.replace("b\n", "two\n");
        let disk = index.replace("n\n", "fourteen\n");
        let c = changes(HEAD, &index, &disk);
        assert_eq!(states(&c), [Staged::Yes, Staged::No]);
    }

    #[test]
    fn a_line_staged_then_changed_again() {
        let index = HEAD.replace("b\n", "two\n");
        let disk = HEAD.replace("b\n", "TWO\n");
        let c = changes(HEAD, &index, &disk);
        // The line in the index between them goes with the one on disk:
        // staged, the one on disk takes its place.
        assert_eq!(
            said(&c),
            [
                one("-b", true, &["-b", "+two"]),
                one("+TWO", false, &["-two", "+TWO"]),
            ]
        );
        assert_eq!(states(&c), [Staged::Partly]);
    }

    #[test]
    fn a_change_staged_then_undone_is_not_shown() {
        let index = HEAD.replace("b\n", "two\n");
        let c = changes(HEAD, &index, HEAD);
        assert!(c.diff.is_empty());
        assert!(c.lines.is_empty() && c.hunks.is_empty());
        assert!(!c.staged.is_empty() && !c.unstaged.is_empty());
    }

    #[test]
    fn lines_after_ones_staged_elsewhere() {
        // Staged, lines put in above: the lines below are further down in
        // the index than at HEAD.
        let index = HEAD.replace("a\n", "0\n0.5\na\n");
        let disk = index.replace("l\n", "twelve\n");
        let c = changes(HEAD, &index, &disk);
        assert_eq!(
            said(&c),
            [
                one("+0", true, &["+0"]),
                one("+0.5", true, &["+0.5"]),
                one("-l", false, &["-l"]),
                one("+twelve", false, &["+twelve"]),
            ]
        );
        // Taken out on disk, below lines staged out above.
        let index = HEAD.replace("a\nb\n", "");
        let disk = index.replace("m\n", "");
        let c = changes(HEAD, &index, &disk);
        assert_eq!(
            said(&c),
            [
                one("-a", true, &["-a"]),
                one("-b", true, &["-b"]),
                one("-m", false, &["-m"]),
            ]
        );
    }

    #[test]
    fn at_the_end_new_and_gone() {
        let disk = format!("{HEAD}p\n");
        let c = changes(HEAD, HEAD, &disk);
        assert_eq!(said(&c), [one("+p", false, &["+p"])]);
        // A new file, staged, then more put in.
        let c = changes("", "a\n", "a\nb\n");
        assert_eq!(
            said(&c),
            [one("+a", true, &["+a"]), one("+b", false, &["+b"])]
        );
        assert_eq!(states(&c), [Staged::Partly]);
        // A file gone from disk, not staged.
        let c = changes("a\nb\n", "a\nb\n", "");
        assert_eq!(
            said(&c),
            [one("-a", false, &["-a"]), one("-b", false, &["-b"])]
        );
    }

    #[test]
    fn mapped_lines_stage_as_the_index_has_them() {
        // What is chosen of the diff of what is not staged makes a patch
        // that applies to the index.
        let index = HEAD.replace("b\n", "two\n");
        let disk = index.replace("d\n", "four\n").replace("f\n", "six\n");
        let c = changes(HEAD, &index, &disk);
        let six = c
            .lines
            .iter()
            .find(|(at, _)| c.diff.split('\n').nth(*at) == Some("+six"))
            .unwrap();
        let patch = crate::partial_patch(&c.unstaged, six.1.lines.as_slice(), false).unwrap();
        assert!(
            patch.contains("+six") && !patch.contains("+four"),
            "{patch}"
        );
    }
}
