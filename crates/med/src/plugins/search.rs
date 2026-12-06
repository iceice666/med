//! Finding plugins: the repositories on GitHub with the topic
//! `med-plugin`, as its search API lists them. Asked only when a program
//! asks, never as med starts, and kept a few minutes in `state.json`:
//! GitHub answers so many searches a minute without a token.

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::process::{Command, Stdio};

/// How long what a search found is used again, in seconds.
pub(crate) const KEPT_SECONDS: u64 = 5 * 60;

/// A repository a search found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Found {
    /// `owner/name`.
    pub(crate) repo: String,
    pub(crate) description: Option<String>,
    pub(crate) stars: u64,
    /// When it last changed, as GitHub writes it.
    pub(crate) updated: String,
    pub(crate) url: String,
}

/// What the search API answers with, as much of it as is used.
#[derive(Deserialize)]
struct Answer {
    items: Option<Vec<Item>>,
    message: Option<String>,
}

#[derive(Deserialize)]
struct Item {
    full_name: String,
    description: Option<String>,
    #[serde(default)]
    stargazers_count: u64,
    #[serde(default)]
    updated_at: String,
    html_url: String,
}

/// The words searched for, as they are kept and compared: the same
/// however they were spaced.
pub(crate) fn words(query: &str) -> String {
    query.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The address to ask for the plugins `query` finds, the most starred
/// first.
pub(crate) fn url(query: &str) -> String {
    let mut q = String::from("topic:med-plugin");
    for word in query.split_whitespace() {
        q.push('+');
        q.push_str(&encoded(word));
    }
    format!("https://api.github.com/search/repositories?q={q}&sort=stars&per_page=50")
}

/// A word as it can be put in an address.
fn encoded(word: &str) -> String {
    let mut out = String::new();
    for byte in word.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// What GitHub answered: the repositories, or what it said instead (a
/// limit reached, say).
pub(crate) fn parse(json: &str) -> Result<Vec<Found>, String> {
    let answer: Answer =
        serde_json::from_str(json).map_err(|error| format!("GitHub's answer: {error}"))?;
    match (answer.items, answer.message) {
        (Some(items), _) => Ok(items
            .into_iter()
            .map(|item| Found {
                repo: item.full_name,
                description: item.description.filter(|text| !text.trim().is_empty()),
                stars: item.stargazers_count,
                updated: item.updated_at,
                url: item.html_url,
            })
            .collect()),
        (None, Some(message)) => Err(format!("GitHub: {message}")),
        (None, None) => Err("GitHub's answer has no repositories".to_string()),
    }
}

/// Ask GitHub, with `curl`. This blocks, and uses the network. A token,
/// if there is one, goes on curl's input, not where `ps` shows it.
pub(crate) fn ask(query: &str, token: Option<String>) -> Result<Vec<Found>, String> {
    let mut command = Command::new("curl");
    command
        .args(["-sSL", "--max-time", "15"])
        .args(["-H", "Accept: application/vnd.github+json"])
        .args(["-H", "X-GitHub-Api-Version: 2022-11-28"])
        .args(["-H", "@-"])
        .arg(url(query))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|error| format!("curl: {error}"))?;
    if let Some(mut input) = child.stdin.take() {
        let header = match token {
            Some(token) => format!("Authorization: Bearer {token}\n"),
            None => String::new(),
        };
        let _ = input.write_all(header.as_bytes());
    }
    let output = child
        .wait_with_output()
        .map_err(|error| format!("curl: {error}"))?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        return Err(format!("curl: {}", said.trim()));
    }
    parse(&String::from_utf8_lossy(&output.stdout))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_github_answers_is_read() {
        let json = r#"{
          "total_count": 2,
          "incomplete_results": false,
          "items": [
            {"full_name": "ada/med-harpoon", "description": "Marks to jump to",
             "stargazers_count": 42, "updated_at": "2026-11-30T10:00:00Z",
             "html_url": "https://github.com/ada/med-harpoon", "forks": 3},
            {"full_name": "bo/med-zig", "description": null,
             "stargazers_count": 0, "updated_at": "2026-01-02T03:04:05Z",
             "html_url": "https://github.com/bo/med-zig"}
          ]
        }"#;
        let found = parse(json).unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].repo, "ada/med-harpoon");
        assert_eq!(found[0].description.as_deref(), Some("Marks to jump to"));
        assert_eq!(found[0].stars, 42);
        assert_eq!(found[0].url, "https://github.com/ada/med-harpoon");
        assert_eq!(found[1].description, None);
        assert_eq!(
            parse(r#"{"message": "API rate limit exceeded"}"#),
            Err("GitHub: API rate limit exceeded".to_string())
        );
        assert!(parse("<html>").is_err());
    }

    #[test]
    fn the_words_searched_for_are_put_in_the_address() {
        assert_eq!(
            url("  git  status "),
            "https://api.github.com/search/repositories\
             ?q=topic:med-plugin+git+status&sort=stars&per_page=50"
        );
        assert!(url("c++ &x").contains("+c%2B%2B+%26x&"));
        assert_eq!(words("  git \t status "), "git status");
    }
}
