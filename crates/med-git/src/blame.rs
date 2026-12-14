//! Who last changed each line of a file: what `git blame --porcelain`
//! prints, read into a line for each of the file's.

use std::collections::HashMap;

/// A line of a file, and the commit it is as it is since.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlameLine {
    /// The commit's whole name: all zeros for a line not committed yet.
    pub hash: String,
    pub author: String,
    /// The day it was written, as the author's clock had it: `2024-03-09`.
    pub date: String,
    pub summary: String,
    /// What the file was called in that commit.
    pub path: String,
    /// The commit before that one and what the file was called in it, if
    /// the file was there: where to look for what the line was before.
    pub previous: Option<(String, String)>,
    pub text: String,
}

impl BlameLine {
    /// Whether any commit has the line: not one changed since the last.
    pub fn is_committed(&self) -> bool {
        self.hash.chars().any(|c| c != '0')
    }
}

/// What is said of a commit, the first time one of its lines comes.
#[derive(Default)]
struct Told {
    author: String,
    time: i64,
    zone: String,
    summary: String,
    path: String,
    previous: Option<(String, String)>,
}

/// The lines of a file, from what `git blame --porcelain` printed.
pub fn parse(out: &str) -> Vec<BlameLine> {
    let mut told: HashMap<&str, Told> = HashMap::new();
    let mut hash = "";
    let mut lines = Vec::new();
    for line in out.split('\n') {
        // The file's own line, after a tab: the last of what is said of it.
        if let Some(text) = line.strip_prefix('\t') {
            let Some(commit) = told.get(hash) else {
                continue;
            };
            lines.push(BlameLine {
                hash: hash.to_string(),
                author: commit.author.clone(),
                date: day_of(commit.time, &commit.zone),
                summary: commit.summary.clone(),
                path: commit.path.clone(),
                previous: commit.previous.clone(),
                text: text.trim_end_matches('\r').to_string(),
            });
            continue;
        }
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        // A commit's name starts what is said of a line.
        if word.len() >= 40 && word.bytes().all(|b| b.is_ascii_hexdigit()) {
            hash = word;
            told.entry(hash).or_default();
            continue;
        }
        let Some(commit) = told.get_mut(hash) else {
            continue;
        };
        match word {
            "author" => commit.author = rest.to_string(),
            "author-time" => commit.time = rest.trim().parse().unwrap_or(0),
            "author-tz" => commit.zone = rest.trim().to_string(),
            "summary" => commit.summary = rest.to_string(),
            "filename" => commit.path = rest.to_string(),
            "previous" => {
                commit.previous = rest
                    .split_once(' ')
                    .map(|(hash, path)| (hash.to_string(), path.to_string()));
            }
            _ => {}
        }
    }
    lines
}

/// The day a time is on a clock set `zone` (`+0800`) from Greenwich's,
/// the time counted in seconds from 1970.
fn day_of(time: i64, zone: &str) -> String {
    let digits = zone.trim_start_matches(['+', '-']);
    let part = |range: std::ops::Range<usize>| -> i64 {
        digits
            .get(range)
            .and_then(|part| part.parse().ok())
            .unwrap_or(0)
    };
    let ahead = part(0..2) * 3600 + part(2..4) * 60;
    let ahead = if zone.starts_with('-') { -ahead } else { ahead };
    // The days since 1970 as a year, a month and a day, counted in the
    // 400 years after which the calendar is the same again, and those
    // from a first of March: then the day a leap year adds is the last.
    let days = (time + ahead).div_euclid(86_400) + 719_468;
    let (era, day) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day - (153 * month + 2) / 5 + 1;
    let (month, next) = if month < 10 {
        (month + 3, 0)
    } else {
        (month - 9, 1)
    };
    format!("{:04}-{month:02}-{day:02}", year + era * 400 + next)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: &str = "1111111111111111111111111111111111111111";
    const TWO: &str = "2222222222222222222222222222222222222222";
    const NONE: &str = "0000000000000000000000000000000000000000";

    #[test]
    fn days_are_the_authors() {
        assert_eq!(day_of(0, "+0000"), "1970-01-01");
        assert_eq!(day_of(951_782_400, "+0000"), "2000-02-29");
        assert_eq!(day_of(1_709_251_199, "+0000"), "2024-02-29");
        assert_eq!(day_of(1_709_251_200, "+0000"), "2024-03-01");
        // The same moment is another day further east, or west.
        assert_eq!(day_of(1_709_251_199, "+0800"), "2024-03-01");
        assert_eq!(day_of(1_709_251_200, "-0530"), "2024-02-29");
        assert_eq!(day_of(1_735_689_599, "+0000"), "2024-12-31");
        assert_eq!(day_of(-1, "+0000"), "1969-12-31");
    }

    #[test]
    fn a_commit_is_told_of_once() {
        let out = format!(
            "{ONE} 1 1 2\n\
             author Ann Lee\n\
             author-mail <ann@example.invalid>\n\
             author-time 1709251200\n\
             author-tz +0000\n\
             committer Ann Lee\n\
             summary the first\n\
             boundary\n\
             filename a.txt\n\
             \tone\n\
             {ONE} 2 2\n\
             \t\ttwo, after a tab\n\
             {TWO} 3 3 1\n\
             author Bo\n\
             author-time 1709337600\n\
             author-tz +0000\n\
             summary the second\n\
             previous {ONE} old.txt\n\
             filename a.txt\n\
             \tthree\n\
             {ONE} 3 4 1\n\
             \t\n\
             {NONE} 5 5 1\n\
             author Not Committed Yet\n\
             author-time 1709424000\n\
             author-tz +0000\n\
             summary Version of a.txt from a.txt\n\
             previous {TWO} a.txt\n\
             filename a.txt\n\
             \tfive\n"
        );
        let lines = parse(&out);
        let texts: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(texts, ["one", "\ttwo, after a tab", "three", "", "five"]);
        let hashes: Vec<&str> = lines.iter().map(|line| line.hash.as_str()).collect();
        assert_eq!(hashes, [ONE, ONE, TWO, ONE, NONE]);
        assert_eq!(lines[1].author, "Ann Lee");
        assert_eq!(lines[1].date, "2024-03-01");
        assert_eq!(lines[3].summary, "the first");
        assert_eq!(lines[0].previous, None);
        assert_eq!(lines[2].author, "Bo");
        assert_eq!(lines[2].date, "2024-03-02");
        assert_eq!(
            lines[2].previous,
            Some((ONE.to_string(), "old.txt".to_string()))
        );
        assert!(lines[2].is_committed());
        assert!(!lines[4].is_committed());
    }
}
