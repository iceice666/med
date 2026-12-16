//! The lines of a log's graph: one row of text for each commit, its lanes
//! side by side as `●`, `│` and the corners that join them.
//!
//! The commits come children first (`git log --topo-order`). Each lane
//! waits for a commit: the one the commit above it named as a parent. A
//! commit is drawn in the first lane that waits for it, or in a free one;
//! the other lanes that wait for it end on its row, joined to it (`╯`).
//! Its first parent is then waited for in its own lane and each other
//! parent in the lane that waits for it already (`┤`), or in a new one
//! (`╮`). A lane keeps its place while it lasts, and a free one is taken
//! again, so that the rows of the first commits are the same however many
//! are read after them.

/// A row: each char, with the lane whose color it is in; `None` for a
/// space.
pub type GraphRow = Vec<(char, Option<usize>)>;

/// The rows of `commits`, each its hash and its parents' hashes. A lane's
/// number tells it from the others that are there at the same time, and
/// lasts as long as the lane: a new lane takes the next number.
pub fn graph<'a>(commits: impl IntoIterator<Item = (&'a str, &'a [String])>) -> Vec<GraphRow> {
    let mut lanes: Vec<Option<(&str, usize)>> = Vec::new();
    let mut next = 0;
    let mut rows = Vec::new();
    for (hash, parents) in commits {
        let waiting = |lanes: &[Option<(&str, usize)>], hash: &str| {
            lanes
                .iter()
                .enumerate()
                .filter(|(_, lane)| lane.is_some_and(|(wanted, _)| wanted == hash))
                .map(|(at, _)| at)
                .collect::<Vec<_>>()
        };
        let found = waiting(&lanes, hash);
        let (me, color) = match found.first() {
            Some(&at) => (at, lanes[at].map_or(0, |(_, color)| color)),
            None => {
                let at = free(&lanes, &[]);
                next += 1;
                (at, next - 1)
            }
        };
        if me == lanes.len() {
            lanes.push(None);
        }
        // What the row is made of before the lanes change.
        let mut cells: Vec<(char, Option<usize>)> = lanes
            .iter()
            .map(|lane| match lane {
                Some((_, color)) => ('│', Some(*color)),
                None => (' ', None),
            })
            .collect();
        cells[me] = ('●', Some(color));
        // Lanes it joins, and lanes it goes on into: (at, corner, color).
        let mut ends = Vec::new();
        for &at in found.iter().skip(1) {
            let color = lanes[at].map(|(_, color)| color);
            ends.push((at, if at > me { '╯' } else { '╰' }, color));
            lanes[at] = None;
        }
        lanes[me] = parents.first().map(|parent| (parent.as_str(), color));
        let ended: Vec<usize> = found.iter().skip(1).copied().collect();
        for parent in parents.iter().skip(1) {
            let others: Vec<usize> = waiting(&lanes, parent)
                .into_iter()
                .filter(|&at| at != me)
                .collect();
            match others.first() {
                Some(&at) => {
                    let color = lanes[at].map(|(_, color)| color);
                    ends.push((at, if at > me { '┤' } else { '├' }, color));
                }
                None => {
                    let mut taken = ended.clone();
                    taken.push(me);
                    let at = free(&lanes, &taken);
                    if at == lanes.len() {
                        lanes.push(None);
                        cells.push((' ', None));
                    }
                    lanes[at] = Some((parent.as_str(), next));
                    ends.push((at, if at > me { '╮' } else { '╭' }, Some(next)));
                    next += 1;
                }
            }
        }
        // Each two chars a lane: its own and the one between it and the
        // next, where the joins run.
        let mut row: GraphRow = Vec::with_capacity(cells.len() * 2);
        for cell in &cells {
            row.push(*cell);
            row.push((' ', None));
        }
        for &(at, corner, color) in &ends {
            row[at * 2] = (corner, color);
            let (from, to) = if at > me { (me, at) } else { (at, me) };
            for cell in &mut row[from * 2 + 1..to * 2] {
                match cell.0 {
                    ' ' | '─' => *cell = ('─', color),
                    '│' | '┼' => *cell = ('┼', color),
                    _ => {}
                }
            }
        }
        while row.last().is_some_and(|&(char, _)| char == ' ') {
            row.pop();
        }
        while lanes.last().is_some_and(Option::is_none) {
            lanes.pop();
        }
        rows.push(row);
    }
    rows
}

/// The first lane that waits for nothing and is not `taken`, or a new one.
fn free(lanes: &[Option<(&str, usize)>], taken: &[usize]) -> usize {
    lanes
        .iter()
        .enumerate()
        .position(|(at, lane)| lane.is_none() && !taken.contains(&at))
        .unwrap_or(lanes.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows as text, for commits written `"hash parent parent"`.
    fn drawn(commits: &[&str]) -> Vec<String> {
        let commits: Vec<(String, Vec<String>)> = commits
            .iter()
            .map(|commit| {
                let mut words = commit.split(' ').map(str::to_string);
                (words.next().unwrap(), words.collect())
            })
            .collect();
        graph(
            commits
                .iter()
                .map(|(hash, parents)| (hash.as_str(), parents.as_slice())),
        )
        .into_iter()
        .map(|row| row.into_iter().map(|(char, _)| char).collect())
        .collect()
    }

    #[test]
    fn a_line_of_commits_is_one_lane() {
        assert_eq!(drawn(&["c b", "b a", "a"]), ["●", "●", "●"]);
    }

    #[test]
    fn a_merge_opens_a_lane_that_ends_where_they_part() {
        // m merges b into c; both come from a.
        assert_eq!(
            drawn(&["m c b", "c a", "b a", "a"]),
            ["●─╮", "● │", "│ ●", "●─╯"]
        );
    }

    #[test]
    fn two_branches_from_one_commit_meet_on_it() {
        assert_eq!(drawn(&["c a", "b a", "a"]), ["●", "│ ●", "●─╯"]);
    }

    #[test]
    fn a_merge_into_a_lane_there_already_joins_it() {
        // e waits for b in its lane; m, beside it, merges b too.
        assert_eq!(
            drawn(&["e b", "m d b", "d a", "b a", "a"]),
            ["●", "├─●", "│ ●", "● │", "●─╯"]
        );
    }

    #[test]
    fn a_join_crosses_the_lanes_between() {
        assert_eq!(drawn(&["c b", "d y", "m z b"]), ["●", "│ ●", "├─┼─●"]);
    }

    #[test]
    fn a_branch_waited_for_in_two_lanes_ends_in_one() {
        assert_eq!(
            drawn(&["m d b", "e b", "d a", "b a", "a"]),
            ["●─╮", "│ │ ●", "● │ │", "│ ●─╯", "●─╯"]
        );
    }

    #[test]
    fn an_octopus_opens_a_lane_for_each_parent() {
        assert_eq!(
            drawn(&["m a b c", "a", "b", "c"]),
            ["●─╮─╮", "● │ │", "  ● │", "    ●"]
        );
    }

    #[test]
    fn a_commit_with_no_parent_ends_its_lane_and_frees_it() {
        assert_eq!(drawn(&["b", "a", "c d", "d"]), ["●", "●", "●", "●"]);
    }

    #[test]
    fn a_parent_never_listed_keeps_its_lane() {
        assert_eq!(drawn(&["c x", "b a", "a"]), ["●", "│ ●", "│ ●"]);
    }

    #[test]
    fn the_first_rows_are_the_same_however_many_follow() {
        let all = ["m c b", "c a", "b a", "a z", "z"];
        let whole = drawn(&all);
        for count in 1..all.len() {
            assert_eq!(drawn(&all[..count]), whole[..count]);
        }
    }

    #[test]
    fn a_lane_keeps_its_color_and_a_new_one_takes_the_next() {
        let commits = [
            ("m", vec!["c".to_string(), "b".to_string()]),
            ("c", vec![]),
            ("b", vec![]),
        ];
        let rows = graph(
            commits
                .iter()
                .map(|(hash, parents)| (*hash, parents.as_slice())),
        );
        assert_eq!(rows[0], [('●', Some(0)), ('─', Some(1)), ('╮', Some(1))]);
        assert_eq!(rows[1], [('●', Some(0)), (' ', None), ('│', Some(1))]);
        assert_eq!(rows[2], [(' ', None), (' ', None), ('●', Some(1))]);
    }
}
