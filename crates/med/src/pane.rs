//! How the window is split: panes side by side and one above another,
//! split again as deep as need be. Each pane has tabs of its own; the
//! tree says only where the panes are.

/// A pane, by a number that stays its own while panes come and go.
pub(crate) type PaneId = usize;

/// Which way a split lays its parts out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Axis {
    /// Side by side, as `:vsplit` makes them.
    Row,
    /// One above another, as `:split` makes them.
    Column,
}

/// Where to go from a pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Direction {
    fn axis(self) -> Axis {
        match self {
            Direction::Left | Direction::Right => Axis::Row,
            Direction::Up | Direction::Down => Axis::Column,
        }
    }

    /// Toward the end of a split: right, or down.
    fn forward(self) -> bool {
        matches!(self, Direction::Right | Direction::Down)
    }
}

/// The panes, as a tree. A split always has two parts or more, and none
/// of its parts is a split the same way: three panes side by side are one
/// split of three. Each part has a weight, its share of the split being
/// its weight over all of theirs: equal weights, equal parts.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Layout {
    Pane(PaneId),
    Split(Axis, Vec<Layout>, Vec<f32>),
}

/// The least share of a split a part is resized to, of the whole split.
pub(crate) const MIN_SHARE: f32 = 0.05;

impl Layout {
    /// A split of `parts`, each as wide or as tall as the others.
    pub(crate) fn even(axis: Axis, parts: Vec<Layout>) -> Layout {
        let weights = vec![1.0; parts.len()];
        Layout::Split(axis, parts, weights)
    }

    /// The panes, from the top left: left to right, top to bottom, as
    /// they are nested.
    pub(crate) fn panes(&self) -> Vec<PaneId> {
        let mut out = Vec::new();
        self.collect(&mut out);
        out
    }

    fn collect(&self, out: &mut Vec<PaneId>) {
        match self {
            Layout::Pane(id) => out.push(*id),
            Layout::Split(_, parts, _) => parts.iter().for_each(|part| part.collect(out)),
        }
    }

    /// Put `new` beside `at`, after it: right of it in a row, below it in
    /// a column. False if there is no pane `at`.
    pub(crate) fn split(&mut self, at: PaneId, axis: Axis, new: PaneId) -> bool {
        self.insert(at, axis, new, true)
    }

    /// Put `new` beside `at`, after it or before it. In a split the same
    /// way, it is a part as big as the parts are on the whole; otherwise
    /// `at` and `new` share the space `at` had.
    pub(crate) fn insert(&mut self, at: PaneId, axis: Axis, new: PaneId, after: bool) -> bool {
        let pair = |at: PaneId| match after {
            true => vec![Layout::Pane(at), Layout::Pane(new)],
            false => vec![Layout::Pane(new), Layout::Pane(at)],
        };
        match self {
            Layout::Pane(id) if *id == at => {
                *self = Layout::even(axis, pair(at));
                true
            }
            Layout::Pane(_) => false,
            Layout::Split(way, parts, weights) => {
                let found = parts.iter().position(|part| *part == Layout::Pane(at));
                match found {
                    Some(index) if *way == axis => {
                        let mean = weights.iter().sum::<f32>() / weights.len() as f32;
                        let index = if after { index + 1 } else { index };
                        parts.insert(index, Layout::Pane(new));
                        weights.insert(index, mean);
                        true
                    }
                    Some(index) => {
                        parts[index] = Layout::even(axis, pair(at));
                        true
                    }
                    None => parts
                        .iter_mut()
                        .any(|part| part.insert(at, axis, new, after)),
                }
            }
        }
    }

    /// Take the pane `id` away, the space it had going to the panes
    /// beside it. False if it is not there, or is the only one.
    pub(crate) fn remove(&mut self, id: PaneId) -> bool {
        let Layout::Split(way, parts, weights) = self else {
            return false;
        };
        let removed = match parts.iter().position(|part| *part == Layout::Pane(id)) {
            Some(index) => {
                parts.remove(index);
                weights.remove(index);
                true
            }
            None => parts.iter_mut().any(|part| part.remove(id)),
        };
        if removed {
            // A part left alone, or a part now split the same way as this:
            // its parts take its place, sharing the space it had.
            let way = *way;
            let mut flat_parts = Vec::new();
            let mut flat_weights = Vec::new();
            for (part, weight) in std::mem::take(parts)
                .into_iter()
                .zip(std::mem::take(weights))
            {
                match part {
                    Layout::Split(inner, inner_parts, inner_weights) if inner == way => {
                        let total: f32 = inner_weights.iter().sum();
                        flat_weights.extend(inner_weights.iter().map(|w| w / total * weight));
                        flat_parts.extend(inner_parts);
                    }
                    part => {
                        flat_parts.push(part);
                        flat_weights.push(weight);
                    }
                }
            }
            *parts = flat_parts;
            *weights = flat_weights;
            if parts.len() == 1 {
                *self = parts.pop().expect("one part");
            }
        }
        removed
    }

    /// The split the pane `id` is a part of, and which part it is.
    fn parent_of(&mut self, id: PaneId) -> Option<(&mut Vec<Layout>, &mut Vec<f32>, usize)> {
        let mut path = Vec::new();
        if !self.path_to(id, &mut path) {
            return None;
        }
        let (&index, outer) = path.split_last()?;
        match self.at_mut(outer)? {
            Layout::Split(_, parts, weights) => Some((parts, weights, index)),
            Layout::Pane(_) => None,
        }
    }

    /// Swap the pane `id` with the part after it in its split, or the part
    /// before it if it is the last: a pane, or a split as it is. Each place
    /// keeps its size. False if it is the only pane.
    pub(crate) fn exchange(&mut self, id: PaneId) -> bool {
        let Some((parts, _, index)) = self.parent_of(id) else {
            return false;
        };
        let other = if index + 1 < parts.len() {
            index + 1
        } else {
            index - 1
        };
        parts.swap(index, other);
        true
    }

    /// Move each part of the split the pane `id` is in one place on,
    /// toward the end (right, down), the last coming round to the first;
    /// or back toward the start. Each place keeps its size. False if it
    /// is the only pane.
    pub(crate) fn rotate(&mut self, id: PaneId, forward: bool) -> bool {
        let Some((parts, _, _)) = self.parent_of(id) else {
            return false;
        };
        match forward {
            true => parts.rotate_right(1),
            false => parts.rotate_left(1),
        }
        true
    }

    /// Make the part the pane `id` is in, in the nearest split `axis` way,
    /// bigger by `share` of that split, or smaller for less than 0: from
    /// the part after it, or before it if it is the last, neither less
    /// than [`MIN_SHARE`]. False if no split is that way.
    pub(crate) fn resize(&mut self, id: PaneId, axis: Axis, share: f32) -> bool {
        let mut path = Vec::new();
        if !self.path_to(id, &mut path) {
            return false;
        }
        // From the innermost split out.
        for depth in (0..path.len()).rev() {
            let index = path[depth];
            if let Some(Layout::Split(way, _, weights)) = self.at_mut(&path[..depth])
                && *way == axis
            {
                let other = if index + 1 < weights.len() {
                    index + 1
                } else {
                    index - 1
                };
                let total: f32 = weights.iter().sum();
                let both = weights[index] + weights[other];
                let least = MIN_SHARE * total;
                let grown =
                    (weights[index] + share * total).clamp(least, (both - least).max(least));
                weights[index] = grown;
                weights[other] = both - grown;
                return true;
            }
        }
        false
    }

    /// Put the line before part `index` of the split at `path` at `at`, a
    /// share of the split from its start: the parts on either side of it
    /// share the space they had, neither less than [`MIN_SHARE`]. Nothing
    /// if there is no such split, or line, any more.
    pub(crate) fn move_line(&mut self, path: &[usize], index: usize, at: f32) {
        let Some(Layout::Split(_, _, weights)) = self.at_mut(path) else {
            return;
        };
        if index == 0 || index >= weights.len() {
            return;
        }
        let total: f32 = weights.iter().sum();
        let before: f32 = weights[..index - 1].iter().sum();
        let both = weights[index - 1] + weights[index];
        let least = MIN_SHARE * total;
        let first = (at * total - before).clamp(least, (both - least).max(least));
        weights[index - 1] = first;
        weights[index] = both - first;
    }

    /// Every part of every split as big as the others beside it.
    pub(crate) fn equalize(&mut self) {
        if let Layout::Split(_, parts, weights) = self {
            weights.iter_mut().for_each(|weight| *weight = 1.0);
            parts.iter_mut().for_each(Layout::equalize);
        }
    }

    /// The pane next to `from` in `direction`, if there is one: in the
    /// nearest split that way, the part beside the one `from` is in, and
    /// in that part the pane on the side nearest `from`.
    pub(crate) fn neighbor(&self, from: PaneId, direction: Direction) -> Option<PaneId> {
        let mut path = Vec::new();
        if !self.path_to(from, &mut path) {
            return None;
        }
        // From the innermost split out.
        let mut node_path = path.as_slice();
        while let Some((&index, outer)) = node_path.split_last() {
            let split = self.at(outer);
            if let Layout::Split(way, parts, _) = split
                && *way == direction.axis()
            {
                let next = match direction.forward() {
                    true => index.checked_add(1).filter(|next| *next < parts.len()),
                    false => index.checked_sub(1),
                };
                if let Some(next) = next {
                    return Some(parts[next].edge(direction));
                }
            }
            node_path = outer;
        }
        None
    }

    /// The indices of the parts, from the top, down to the pane `id`.
    fn path_to(&self, id: PaneId, path: &mut Vec<usize>) -> bool {
        match self {
            Layout::Pane(here) => *here == id,
            Layout::Split(_, parts, _) => parts.iter().enumerate().any(|(index, part)| {
                path.push(index);
                let found = part.path_to(id, path);
                if !found {
                    path.pop();
                }
                found
            }),
        }
    }

    fn at(&self, path: &[usize]) -> &Layout {
        path.iter().fold(self, |node, index| match node {
            Layout::Split(_, parts, _) => &parts[*index],
            Layout::Pane(_) => node,
        })
    }

    /// The part at `path`, if the layout still has it.
    fn at_mut(&mut self, path: &[usize]) -> Option<&mut Layout> {
        let mut node = self;
        for index in path {
            node = match node {
                Layout::Split(_, parts, _) => parts.get_mut(*index)?,
                Layout::Pane(_) => return None,
            };
        }
        Some(node)
    }

    /// The pane of this part that is met first coming in `direction`: its
    /// leftmost going right, its rightmost going left; across a split
    /// the other way, its first.
    fn edge(&self, direction: Direction) -> PaneId {
        match self {
            Layout::Pane(id) => *id,
            Layout::Split(way, parts, _) => {
                let part = match *way == direction.axis() && !direction.forward() {
                    true => parts.last(),
                    false => parts.first(),
                };
                part.expect("a split has parts").edge(direction)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Axis::{Column, Row};
    use super::Direction::{Down, Left, Right, Up};
    use super::*;

    fn pane(id: PaneId) -> Layout {
        Layout::Pane(id)
    }

    #[test]
    fn splitting_the_same_way_adds_a_part() {
        let mut layout = pane(0);
        assert!(layout.split(0, Row, 1));
        assert!(layout.split(0, Row, 2));
        assert_eq!(layout, Layout::even(Row, vec![pane(0), pane(2), pane(1)]));
        assert_eq!(layout.panes(), [0, 2, 1]);
        assert!(!layout.split(9, Row, 3));
    }

    #[test]
    fn splitting_the_other_way_nests() {
        let mut layout = pane(0);
        layout.split(0, Row, 1);
        layout.split(1, Column, 2);
        assert_eq!(
            layout,
            Layout::even(
                Row,
                vec![pane(0), Layout::even(Column, vec![pane(1), pane(2)])]
            )
        );
        assert_eq!(layout.panes(), [0, 1, 2]);
    }

    #[test]
    fn removing_gives_the_space_back() {
        let mut layout = pane(0);
        layout.split(0, Row, 1);
        layout.split(1, Column, 2);
        assert!(layout.remove(2));
        assert_eq!(layout, Layout::even(Row, vec![pane(0), pane(1)]));
        assert!(layout.remove(0));
        assert_eq!(layout, pane(1));
        // The last pane stays.
        assert!(!layout.remove(1));
        assert!(!layout.remove(7));
    }

    #[test]
    fn removing_flattens_what_is_left_the_same_way() {
        // 0 | (1 / (2 | 3)): without 1, the column is (2 | 3) alone, which
        // goes into the row beside 0, 2 and 3 sharing the half it had.
        let mut layout = pane(0);
        layout.split(0, Row, 1);
        layout.split(1, Column, 2);
        layout.split(2, Row, 3);
        assert!(layout.remove(1));
        assert_eq!(
            layout,
            Layout::Split(Row, vec![pane(0), pane(2), pane(3)], vec![1.0, 0.5, 0.5])
        );
    }

    #[test]
    fn neighbors_by_direction() {
        // 0 | (1 / 2)
        let mut layout = pane(0);
        layout.split(0, Row, 1);
        layout.split(1, Column, 2);
        assert_eq!(layout.neighbor(0, Right), Some(1));
        assert_eq!(layout.neighbor(0, Left), None);
        assert_eq!(layout.neighbor(0, Down), None);
        assert_eq!(layout.neighbor(1, Down), Some(2));
        assert_eq!(layout.neighbor(2, Up), Some(1));
        assert_eq!(layout.neighbor(2, Left), Some(0));
        assert_eq!(layout.neighbor(1, Right), None);
        assert_eq!(layout.neighbor(9, Right), None);
    }

    #[test]
    fn going_left_comes_in_at_the_right_edge() {
        // (0 | 1) / 2, then 2 split into 2 | 3: up from 3 is the column's
        // first part, the row 0 | 1, entered at its first pane.
        let mut layout = pane(0);
        layout.split(0, Column, 2);
        layout.split(0, Row, 1);
        layout.split(2, Row, 3);
        assert_eq!(layout.neighbor(3, Up), Some(0));
        assert_eq!(layout.neighbor(3, Left), Some(2));
        assert_eq!(layout.neighbor(1, Left), Some(0));
        // ((0 | 1) / 2) | 3: left from 3 goes into the column at its top,
        // and into the row there at its right.
        let mut layout = pane(0);
        layout.split(0, Row, 3);
        layout.split(0, Column, 2);
        layout.split(0, Row, 1);
        assert_eq!(layout.neighbor(3, Left), Some(1));
        assert_eq!(layout.neighbor(1, Right), Some(3));
        assert_eq!(layout.neighbor(2, Right), Some(3));
    }

    fn weights(layout: &Layout) -> Vec<f32> {
        match layout {
            Layout::Split(_, _, weights) => weights.clone(),
            Layout::Pane(_) => Vec::new(),
        }
    }

    fn close(a: &[f32], b: &[f32]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4)
    }

    #[test]
    fn inserting_before_and_after() {
        let mut layout = pane(0);
        assert!(layout.insert(0, Row, 1, false));
        assert!(layout.insert(0, Column, 2, false));
        assert_eq!(
            layout,
            Layout::even(
                Row,
                vec![pane(1), Layout::even(Column, vec![pane(2), pane(0)])]
            )
        );
    }

    #[test]
    fn a_new_part_is_as_big_as_the_parts_are() {
        let mut layout = pane(0);
        layout.split(0, Row, 1);
        assert!(layout.resize(0, Row, 0.25));
        assert!(close(&weights(&layout), &[1.5, 0.5]));
        layout.split(1, Row, 2);
        assert!(close(&weights(&layout), &[1.5, 0.5, 1.0]));
    }

    #[test]
    fn removing_shares_the_space_out() {
        // 0 | (1 / (2 | 3)) with 0 three times as wide: without 1, 2 and 3
        // share what the column had, and 0 keeps its width.
        let mut layout = pane(0);
        layout.split(0, Row, 1);
        layout.split(1, Column, 2);
        layout.split(2, Row, 3);
        layout.resize(0, Row, 0.25);
        assert!(close(&weights(&layout), &[1.5, 0.5]));
        layout.remove(1);
        assert_eq!(layout.panes(), [0, 2, 3]);
        assert!(close(&weights(&layout), &[1.5, 0.25, 0.25]));
    }

    #[test]
    fn resizing_takes_from_the_part_beside_and_stops_short() {
        let mut layout = pane(0);
        layout.split(0, Row, 1);
        layout.split(1, Row, 2);
        // The last takes from the one before it.
        assert!(layout.resize(2, Row, 1.0 / 6.0));
        assert!(close(&weights(&layout), &[1.0, 0.5, 1.5]));
        // Never past the least share of the part it takes from.
        assert!(layout.resize(0, Row, 1.0));
        assert!(close(&weights(&layout), &[1.35, 0.15, 1.5]));
        assert!(layout.resize(0, Row, -1.0));
        assert!(close(&weights(&layout), &[0.15, 1.35, 1.5]));
        // No split that way, or no such pane.
        assert!(!layout.resize(0, Column, 0.1));
        assert!(!layout.resize(9, Row, 0.1));
        // Up and down in a column inside the row: the column's own sizes.
        layout.split(1, Column, 3);
        assert!(layout.resize(3, Column, 0.25));
        let Layout::Split(_, parts, _) = &layout else {
            panic!()
        };
        assert!(close(&weights(&parts[1]), &[0.5, 1.5]));
        layout.equalize();
        assert!(close(&weights(&layout), &[1.0, 1.0, 1.0]));
        let Layout::Split(_, parts, _) = &layout else {
            panic!()
        };
        assert!(close(&weights(&parts[1]), &[1.0, 1.0]));
    }

    #[test]
    fn the_line_between_two_parts_moves() {
        let mut layout = pane(0);
        layout.split(0, Row, 1);
        layout.split(1, Row, 2);
        // The line before the third part, at three quarters of the way.
        layout.move_line(&[], 2, 0.75);
        assert!(close(&weights(&layout), &[1.0, 1.25, 0.75]));
        // Not past the part before it.
        layout.move_line(&[], 2, 0.0);
        assert!(close(&weights(&layout), &[1.0, 0.15, 1.85]));
        // There is no line before the first part.
        layout.move_line(&[], 0, 0.5);
        assert!(close(&weights(&layout), &[1.0, 0.15, 1.85]));
    }

    #[test]
    fn exchanging_and_rotating_keep_the_places_sizes() {
        // 0 | (1 / 2) | 3, 0 wider than the rest.
        let mut layout = pane(0);
        layout.split(0, Row, 1);
        layout.split(1, Row, 3);
        layout.split(1, Column, 2);
        layout.resize(0, Row, 0.25);
        let before = weights(&layout);
        // With the part after it: the column as it is.
        assert!(layout.exchange(0));
        assert_eq!(layout.panes(), [1, 2, 0, 3]);
        assert_eq!(weights(&layout), before);
        // The last with the one before it.
        assert!(layout.exchange(3));
        assert_eq!(layout.panes(), [1, 2, 3, 0]);
        // In the column, the two panes.
        assert!(layout.exchange(1));
        assert_eq!(layout.panes(), [2, 1, 3, 0]);
        // The row round, on and back.
        assert!(layout.rotate(3, true));
        assert_eq!(layout.panes(), [0, 2, 1, 3]);
        assert!(layout.rotate(3, false));
        assert_eq!(layout.panes(), [2, 1, 3, 0]);
        assert_eq!(weights(&layout), before);
        // One pane alone has nothing to exchange with.
        let mut alone = pane(0);
        assert!(!alone.exchange(0));
        assert!(!alone.rotate(0, true));
    }
}
