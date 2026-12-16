//! Lists of places to go through one by one: the references to a name,
//! the lines a search found. A list stays once a place of it was gone
//! to, so that the next can be, and the last few lists are kept to go
//! back to.
//!
//! Nothing here knows of windows or files: the workspace has a
//! [`Places`], and goes where it says.

use med_lisp::Value;
use std::path::{Path, PathBuf};

/// How many lists are kept. One more, and the oldest goes.
pub const MAX_LISTS: usize = 10;

/// A place in a file.
#[derive(Clone)]
pub struct PlaceItem {
    pub path: PathBuf,
    /// Counted from 0.
    pub line: usize,
    /// Counted from 0: in chars, or in UTF-16 units if `utf16`.
    pub col: usize,
    /// `col` is as a language server counts it.
    pub utf16: bool,
    /// What is said of the place: the text of its line, or a label.
    pub text: String,
    /// What else the program that listed the place said of it, by name:
    /// its own to read back.
    pub extra: Vec<(String, Value)>,
}

/// Places to go through, and which of them was gone to last.
#[derive(Clone)]
pub struct PlaceList {
    /// Its own among every list there was.
    pub id: u64,
    /// What the places are, in the plural: `references`.
    pub title: String,
    pub items: Vec<PlaceItem>,
    /// The place gone to last. `None` until one was.
    pub index: Option<usize>,
}

impl PlaceList {
    /// The place gone to last.
    pub fn item(&self) -> Option<&PlaceItem> {
        self.items.get(self.index?)
    }
}

/// What a step through a list came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Another place is the one gone to.
    Moved,
    /// It was at the first place already, and stays.
    First,
    /// It was at the last place already, and stays.
    Last,
}

/// The lists of a window, the newest last, and the one in use.
#[derive(Default)]
pub struct Places {
    lists: Vec<PlaceList>,
    current: usize,
    next_id: u64,
}

impl Places {
    /// The list in use.
    pub fn current(&self) -> Option<&PlaceList> {
        self.lists.get(self.current)
    }

    /// Every list kept, the oldest first.
    pub fn lists(&self) -> impl Iterator<Item = &PlaceList> {
        self.lists.iter()
    }

    /// The place `item` of the list `list`, which is in the file at
    /// `path`, is at `line` and `col` now, from 0, the column in chars:
    /// its text went there.
    pub fn moved(&mut self, list: u64, item: usize, path: &Path, line: usize, col: usize) {
        let list = self.lists.iter_mut().find(|kept| kept.id == list);
        let place = list.and_then(|list| list.items.get_mut(item));
        if let Some(place) = place.filter(|place| place.path == path) {
            (place.line, place.col, place.utf16) = (line, col, false);
        }
    }

    /// Which list is in use, from 1, and how many there are.
    pub fn position(&self) -> (usize, usize) {
        match self.lists.len() {
            0 => (0, 0),
            count => (self.current + 1, count),
        }
    }

    fn list(&mut self, title: String, items: Vec<PlaceItem>) -> PlaceList {
        self.next_id += 1;
        PlaceList {
            id: self.next_id,
            title,
            items,
            index: None,
        }
    }

    /// Make a new list the one in use, after the one that was: lists
    /// newer than that one go, as does the oldest when there are too
    /// many. The ids of the lists that went.
    pub fn push(&mut self, title: impl Into<String>, items: Vec<PlaceItem>) -> Vec<u64> {
        let list = self.list(title.into(), items);
        let keep = (self.current + 1).min(self.lists.len());
        let mut gone: Vec<u64> = self.lists.drain(keep..).map(|list| list.id).collect();
        self.lists.push(list);
        while self.lists.len() > MAX_LISTS {
            gone.push(self.lists.remove(0).id);
        }
        self.current = self.lists.len() - 1;
        gone
    }

    /// Put a list in the place of the one in use if that has the same
    /// title, and [`push`](Self::push) it otherwise. The place gone to
    /// last stays the one gone to last where the new list has it too.
    /// The ids of the lists that went.
    pub fn replace(&mut self, title: impl Into<String>, items: Vec<PlaceItem>) -> Vec<u64> {
        let title = title.into();
        let Some(old) = self
            .lists
            .get(self.current)
            .filter(|old| old.title == title)
        else {
            return self.push(title, items);
        };
        let (gone, at) = (old.id, old.item().cloned());
        let mut list = self.list(title, items);
        list.index = at.and_then(|at| {
            let same = |item: &PlaceItem| {
                item.path == at.path && item.line == at.line && item.text == at.text
            };
            list.items.iter().position(same)
        });
        self.lists[self.current] = list;
        vec![gone]
    }

    /// Go `by` places on in the list in use, or back. From a list no
    /// place of which was gone to, the first step on is to its first
    /// place. `None` with no list, or none with a place.
    pub fn step(&mut self, by: isize) -> Option<Step> {
        let list = self.lists.get_mut(self.current)?;
        let last = list.items.len().checked_sub(1)? as isize;
        let from = list.index.map_or(-1, |index| index as isize);
        let to = from.saturating_add(by).clamp(0, last);
        if to == from {
            return Some(if by < 0 { Step::First } else { Step::Last });
        }
        list.index = Some(to as usize);
        Some(Step::Moved)
    }

    /// Make the place at `index` of the list in use the one gone to.
    /// Whether there is such a place.
    pub fn go(&mut self, index: usize) -> bool {
        match self.lists.get_mut(self.current) {
            Some(list) if index < list.items.len() => {
                list.index = Some(index);
                true
            }
            _ => false,
        }
    }

    /// Use the list before the one in use. Whether there is one.
    pub fn older(&mut self) -> bool {
        let there = self.current > 0;
        if there {
            self.current -= 1;
        }
        there
    }

    /// Use the list after the one in use. Whether there is one.
    pub fn newer(&mut self) -> bool {
        let there = self.current + 1 < self.lists.len();
        if there {
            self.current += 1;
        }
        there
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(names: &[&str]) -> Vec<PlaceItem> {
        let item = |(line, name): (usize, &&str)| PlaceItem {
            path: PathBuf::from("a.rs"),
            line,
            col: 0,
            utf16: false,
            text: name.to_string(),
            extra: Vec::new(),
        };
        names.iter().enumerate().map(item).collect()
    }

    fn title(places: &Places) -> &str {
        &places.current().unwrap().title
    }

    fn index(places: &Places) -> Option<usize> {
        places.current().unwrap().index
    }

    #[test]
    fn lists_are_gone_back_to_with_where_each_was() {
        let mut places = Places::default();
        assert_eq!(places.position(), (0, 0));
        assert!(!places.older() && !places.newer());
        for name in ["one", "two", "three"] {
            assert!(places.push(name, items(&["a", "b"])).is_empty());
        }
        assert_eq!((title(&places), places.position()), ("three", (3, 3)));
        places.go(1);
        assert!(places.older() && places.older());
        assert_eq!((title(&places), index(&places)), ("one", None));
        assert!(!places.older());
        places.go(0);
        assert!(places.newer());
        assert_eq!((title(&places), places.position()), ("two", (2, 3)));
        // Each list is where it was left.
        assert!(places.newer() && !places.newer());
        assert_eq!((title(&places), index(&places)), ("three", Some(1)));
        assert!(places.older() && places.older());
        assert_eq!((title(&places), index(&places)), ("one", Some(0)));
    }

    #[test]
    fn the_oldest_list_goes_when_there_are_too_many() {
        let mut places = Places::default();
        let mut gone = Vec::new();
        for n in 0..=MAX_LISTS {
            gone.extend(places.push(n.to_string(), items(&["a"])));
        }
        // The first list made, which was the first to have an id.
        assert_eq!(gone, [1]);
        assert_eq!(places.position(), (MAX_LISTS, MAX_LISTS));
        while places.older() {}
        assert_eq!(title(&places), "1");
    }

    #[test]
    fn steps_stop_at_the_ends() {
        let mut places = Places::default();
        assert_eq!(places.step(1), None);
        places.push("none", Vec::new());
        assert_eq!(places.step(1), None);
        assert!(!places.go(0));

        places.push("some", items(&["a", "b", "c", "d"]));
        // The first step is to the first place.
        assert_eq!(
            (places.step(1), index(&places)),
            (Some(Step::Moved), Some(0))
        );
        assert_eq!(
            (places.step(2), index(&places)),
            (Some(Step::Moved), Some(2))
        );
        // Past the end is the end, and from there nowhere.
        assert_eq!(
            (places.step(5), index(&places)),
            (Some(Step::Moved), Some(3))
        );
        assert_eq!(
            (places.step(1), index(&places)),
            (Some(Step::Last), Some(3))
        );
        assert_eq!(
            (places.step(-1), index(&places)),
            (Some(Step::Moved), Some(2))
        );
        assert_eq!(
            (places.step(-9), index(&places)),
            (Some(Step::Moved), Some(0))
        );
        assert_eq!(
            (places.step(-1), index(&places)),
            (Some(Step::First), Some(0))
        );

        // With a count, the first step goes that many places in; and a
        // step back from before the first place is to the first.
        places.push("more", items(&["a", "b", "c"]));
        assert_eq!(
            (places.step(3), index(&places)),
            (Some(Step::Moved), Some(2))
        );
        places.push("back", items(&["a", "b"]));
        assert_eq!(
            (places.step(-1), index(&places)),
            (Some(Step::Moved), Some(0))
        );

        assert!(places.go(1) && !places.go(2));
        assert_eq!(index(&places), Some(1));
        // A list of one place is at both its ends.
        places.push("one", items(&["a"]));
        places.go(0);
        assert_eq!(places.step(1), Some(Step::Last));
        assert_eq!(places.step(-1), Some(Step::First));
    }

    #[test]
    fn a_list_takes_the_place_of_one_of_its_title() {
        let mut places = Places::default();
        places.push("errors", items(&["a", "b", "c"]));
        places.go(1);
        let first = places.current().unwrap().id;

        // The place gone to last is found again, wherever it is now.
        let mut next = items(&["x", "b"]);
        next[1].line = 1;
        assert_eq!(places.replace("errors", next), [first]);
        assert_eq!(places.position(), (1, 1));
        assert_eq!(index(&places), Some(1));
        assert_ne!(places.current().unwrap().id, first);

        // Gone from the list, no place of it was gone to.
        places.replace("errors", items(&["x", "y"]));
        assert_eq!((places.position(), index(&places)), ((1, 1), None));

        // Another title is another list.
        assert!(places.replace("references", items(&["r"])).is_empty());
        assert_eq!((title(&places), places.position()), ("references", (2, 2)));
    }

    #[test]
    fn a_place_is_where_its_text_went() {
        let mut places = Places::default();
        places.push("one", items(&["a", "b"]));
        let mut served = items(&["c"]);
        served[0].utf16 = true;
        places.push("two", served);
        let ids: Vec<u64> = places.lists().map(|list| list.id).collect();
        assert_eq!(ids, [1, 2]);

        places.moved(1, 1, Path::new("a.rs"), 7, 3);
        places.moved(2, 0, Path::new("a.rs"), 4, 2);
        // Not of that file, not of that list, not a list there is.
        places.moved(1, 0, Path::new("b.rs"), 9, 9);
        places.moved(1, 5, Path::new("a.rs"), 9, 9);
        places.moved(3, 0, Path::new("a.rs"), 9, 9);
        let at = |list: usize, item: usize| {
            let place = &places.lists().nth(list).unwrap().items[item];
            (place.line, place.col, place.utf16)
        };
        assert_eq!(at(0, 0), (0, 0, false));
        assert_eq!(at(0, 1), (7, 3, false));
        // A column in chars from now on.
        assert_eq!(at(1, 0), (4, 2, false));
    }

    #[test]
    fn a_new_list_goes_after_the_one_in_use() {
        let mut places = Places::default();
        for name in ["one", "two", "three"] {
            places.push(name, items(&["a"]));
        }
        let newer: Vec<u64> = vec![2, 3];
        assert!(places.older() && places.older());
        assert_eq!(places.push("four", items(&["a"])), newer);
        assert_eq!((title(&places), places.position()), ("four", (2, 2)));
        assert!(places.older() && !places.older());
        assert_eq!(title(&places), "one");
    }
}
