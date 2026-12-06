//! The version of med a plugin needs, as its `module` form's `:med`
//! gives it: only `>=` is understood.

/// This med's version.
pub(crate) const MED: &str = env!("CARGO_PKG_VERSION");

/// Whether med at version `have` is what `needs` (`">=0.3.0"`) asks for;
/// if not, what to say.
pub(crate) fn check(needs: &str, have: &str) -> Result<(), String> {
    let Some(least) = needs.trim().strip_prefix(">=") else {
        return Err(format!(
            ":med {needs:?} is not understood: only >= is, as \">=0.3.0\""
        ));
    };
    let (Some(least_parts), Some(have_parts)) = (parts(least), parts(have)) else {
        return Err(format!(":med {needs:?} is not a version"));
    };
    if have_parts >= least_parts {
        Ok(())
    } else {
        Err(format!("it needs med {}, and this is {have}", needs.trim()))
    }
}

/// `1.2.3` as numbers to compare, `1.2` being `1.2.0`. What follows a `-`
/// (`1.2.3-beta`) is not looked at.
fn parts(version: &str) -> Option<[u64; 3]> {
    let version = version.trim();
    let version = version
        .split_once('-')
        .map_or(version, |(numbers, _)| numbers);
    let mut parts = [0; 3];
    let mut given = version.split('.');
    for part in &mut parts {
        match given.next() {
            Some(text) => *part = text.parse().ok()?,
            None => break,
        }
    }
    if given.next().is_some() || version.is_empty() {
        return None;
    }
    Some(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_compared_part_by_part() {
        assert_eq!(check(">=0.2.6", "0.2.6"), Ok(()));
        assert_eq!(check(" >= 0.2 ", "0.2.6"), Ok(()));
        assert_eq!(check(">=0.2.10", "0.3.0"), Ok(()));
        assert_eq!(check(">=1", "1.0.0-beta"), Ok(()));
        assert_eq!(
            check(">=0.10.0", "0.9.9"),
            Err("it needs med >=0.10.0, and this is 0.9.9".into())
        );
        assert_eq!(
            check("^0.3", "0.3.0"),
            Err(":med \"^0.3\" is not understood: only >= is, as \">=0.3.0\"".into())
        );
        assert_eq!(
            check(">=x", "0.3.0"),
            Err(":med \">=x\" is not a version".into())
        );
        assert_eq!(
            check(">=1.2.3.4", "0.3.0"),
            Err(":med \">=1.2.3.4\" is not a version".into())
        );
        assert!(check(&format!(">={MED}"), MED).is_ok());
    }
}
