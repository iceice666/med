//! Numbers in a line of text, for `edit.increment` and `edit.decrement`.
//!
//! Three ways of writing a number are known: decimal (`42`, `-7`, `007`),
//! hexadecimal after `0x` and binary after `0b`. There is no octal: `007`
//! is seven, written with three digits.

/// A number found in a line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Number {
    /// Its columns in the line, in chars: `start..end`, the sign and the
    /// `0x` included.
    pub start: usize,
    pub end: usize,
    kind: Kind,
    /// Its digits, without the sign and without the `0x`.
    digits: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Decimal {
        negative: bool,
    },
    /// With the two characters before the digits (`0x`, `0X`).
    Hex([char; 2]),
    Binary([char; 2]),
}

/// The first number in `line` that ends after the column `from`: the one
/// `from` is on, or the next one. `None` when it does not start before
/// the column `until`.
pub(crate) fn find(line: &str, from: usize, until: usize) -> Option<Number> {
    let chars: Vec<char> = line.chars().collect();
    let mut at = 0;
    while at < chars.len() {
        if !chars[at].is_ascii_digit() {
            at += 1;
            continue;
        }
        let number = number_at(&chars, at);
        if number.end > from {
            return (number.start < until).then_some(number);
        }
        at = number.end;
    }
    None
}

/// The number whose first digit is at `at`.
fn number_at(chars: &[char], at: usize) -> Number {
    let run = |from: usize, digit: fn(&char) -> bool| {
        let len = chars[from..].iter().take_while(|c| digit(c)).count();
        chars[from..from + len].iter().collect::<String>()
    };
    let prefixed = |letter: char, digit: fn(&char) -> bool| {
        let is_prefix = chars[at] == '0'
            && chars.get(at + 1).map(char::to_ascii_lowercase) == Some(letter)
            && chars.get(at + 2).is_some_and(digit);
        is_prefix.then(|| ([chars[at], chars[at + 1]], run(at + 2, digit)))
    };
    if let Some((prefix, digits)) = prefixed('x', |c| c.is_ascii_hexdigit()) {
        let end = at + 2 + digits.len();
        return Number {
            start: at,
            end,
            kind: Kind::Hex(prefix),
            digits,
        };
    }
    if let Some((prefix, digits)) = prefixed('b', |c| matches!(c, '0' | '1')) {
        let end = at + 2 + digits.len();
        return Number {
            start: at,
            end,
            kind: Kind::Binary(prefix),
            digits,
        };
    }
    let digits = run(at, |c| c.is_ascii_digit());
    // A `-` just before is the sign, but not after a letter or a digit:
    // the `-` of `foo-1` joins two words.
    let negative = at > 0 && chars[at - 1] == '-' && !(at > 1 && chars[at - 2].is_alphanumeric());
    Number {
        start: at - usize::from(negative),
        end: at + digits.len(),
        kind: Kind::Decimal { negative },
        digits,
    }
}

impl Number {
    /// The number with `delta` added, written the way it was: letters of
    /// the same case, and as many digits at least for one after `0x` or
    /// `0b`, or a decimal one that began with a zero. Past what an `i64`
    /// holds (or a `u64`, for the two that have no sign) it stops there.
    pub(crate) fn add(&self, delta: i64) -> String {
        let width = self.digits.len();
        match self.kind {
            Kind::Decimal { negative } => {
                let width = match self.digits.starts_with('0') {
                    true => width,
                    false => 0,
                };
                // More digits than fit: the largest there is.
                let size = self.digits.parse::<i64>().unwrap_or(i64::MAX);
                let value = if negative { -size } else { size };
                let sum = value.saturating_add(delta);
                let sign = if sum < 0 { "-" } else { "" };
                format!("{sign}{:0width$}", sum.unsigned_abs())
            }
            Kind::Hex(prefix) => {
                let sum = add_unsigned(u64::from_str_radix(&self.digits, 16), delta);
                let upper = self.digits.chars().any(|c| c.is_ascii_uppercase());
                let digits = match upper {
                    true => format!("{sum:0width$X}"),
                    false => format!("{sum:0width$x}"),
                };
                format!("{}{}{digits}", prefix[0], prefix[1])
            }
            Kind::Binary(prefix) => {
                let sum = add_unsigned(u64::from_str_radix(&self.digits, 2), delta);
                format!("{}{}{sum:0width$b}", prefix[0], prefix[1])
            }
        }
    }
}

fn add_unsigned(value: Result<u64, std::num::ParseIntError>, delta: i64) -> u64 {
    let value = value.unwrap_or(u64::MAX);
    match delta < 0 {
        true => value.saturating_sub(delta.unsigned_abs()),
        false => value.saturating_add(delta.unsigned_abs()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `line` with `delta` added to the first number from the column `from`.
    fn added(line: &str, from: usize, delta: i64) -> Option<String> {
        let number = find(line, from, usize::MAX)?;
        let chars: Vec<char> = line.chars().collect();
        let before: String = chars[..number.start].iter().collect();
        let after: String = chars[number.end..].iter().collect();
        Some(format!("{before}{}{after}", number.add(delta)))
    }

    #[test]
    fn decimal() {
        assert_eq!(added("x = 9", 0, 1).as_deref(), Some("x = 10"));
        assert_eq!(added("-1", 0, 1).as_deref(), Some("0"));
        assert_eq!(added("0", 0, -1).as_deref(), Some("-1"));
        assert_eq!(added("a -5 b", 0, 10).as_deref(), Some("a 5 b"));
        // Not a sign after a word or a number.
        assert_eq!(added("foo-1", 0, 1).as_deref(), Some("foo-2"));
        assert_eq!(added("3-1", 1, 1).as_deref(), Some("3-2"));
        // The digits it had, at least.
        assert_eq!(added("007", 0, 1).as_deref(), Some("008"));
        assert_eq!(added("099", 0, 1).as_deref(), Some("100"));
        assert_eq!(added("-007", 0, 8).as_deref(), Some("001"));
        assert_eq!(added("x86", 0, 1).as_deref(), Some("x87"));
        assert_eq!(added("10", 0, -1).as_deref(), Some("9"));
        assert_eq!(added("100", 0, -99).as_deref(), Some("1"));
        assert_eq!(added("字 9", 0, 1).as_deref(), Some("字 10"));
    }

    #[test]
    fn hex_and_binary() {
        assert_eq!(added("0xff", 0, 1).as_deref(), Some("0x100"));
        assert_eq!(added("0x0F", 0, 1).as_deref(), Some("0x10"));
        assert_eq!(added("0XaB", 0, 1).as_deref(), Some("0XAC"));
        assert_eq!(added("0x10", 0, -1).as_deref(), Some("0x0f"));
        assert_eq!(added("0x0", 0, -1).as_deref(), Some("0x0"));
        assert_eq!(added("0b011", 0, 1).as_deref(), Some("0b100"));
        assert_eq!(added("0b1", 0, 1).as_deref(), Some("0b10"));
        // Not a prefix with no digit after it.
        assert_eq!(added("0xg", 0, 1).as_deref(), Some("1xg"));
        assert_eq!(added("0b2", 0, 1).as_deref(), Some("1b2"));
    }

    #[test]
    fn which_number() {
        // The one the column is on, its last digit too; else the next.
        assert_eq!(added("1 22 3", 2, 1).as_deref(), Some("1 23 3"));
        assert_eq!(added("1 22 3", 3, 1).as_deref(), Some("1 23 3"));
        assert_eq!(added("1 22 3", 4, 1).as_deref(), Some("1 22 4"));
        assert_eq!(added("a -5", 2, 1).as_deref(), Some("a -4"));
        assert_eq!(added("0xff", 3, 1).as_deref(), Some("0x100"));
        assert_eq!(added("none", 0, 1), None);
        assert_eq!(added("1 a", 1, 1), None);
        // Only one that starts before the end asked for.
        assert_eq!(find("ab 12", 0, 3), None);
        assert!(find("ab 12", 0, 4).is_some());
    }

    #[test]
    fn stops_at_the_limits() {
        let max = i64::MAX.to_string();
        assert_eq!(added(&max, 0, 1).as_deref(), Some(max.as_str()));
        assert_eq!(
            added("99999999999999999999", 0, 1).as_deref(),
            Some("9223372036854775807")
        );
        let min = format!("-{max}");
        assert_eq!(
            added(&min, 0, -5).as_deref(),
            Some(i64::MIN.to_string().as_str())
        );
        assert_eq!(
            added("0xffffffffffffffff", 0, 1).as_deref(),
            Some("0xffffffffffffffff")
        );
    }
}
