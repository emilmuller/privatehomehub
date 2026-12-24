//! What people type or paste to sign in, the way services want it.

use zeroize::Zeroizing;

/// Pages and programs put these into what people copy, and nobody sees them.
fn is_invisible(c: char) -> bool {
    let is_mark = matches!(c, '\u{ad}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
    is_mark || c.is_control() && !c.is_whitespace()
}

/// A name or an email address without what came along with it.
pub fn typed_name(typed: &str) -> String {
    typed.chars().filter(|c| !is_invisible(*c)).collect::<String>().trim().to_owned()
}

/// The passwords that somebody may have meant, the most likely one first, and none if there is nothing.
///
/// Many services show the ones for other programs in groups, such as `abcd efgh`, and the spaces are only there to make them
/// easier to read. But a password that somebody made up can have spaces of its own, so both ways count.
pub fn typed_passwords(typed: &str) -> Vec<Zeroizing<String>> {
    let seen = typed.chars().filter(|c| !is_invisible(*c));
    // The space of a web page often is one of the special ones.
    let seen: Zeroizing<String> = Zeroizing::new(seen.map(|c| if c.is_whitespace() { ' ' } else { c }).collect());
    let whole = Zeroizing::new(seen.trim().to_owned());
    let joined = Zeroizing::new(whole.replace(' ', ""));
    let looks_grouped = {
        let mut groups = whole.split(' ').map(|group| group.chars().count());
        let first = groups.next().unwrap_or_default();
        first >= 3 && groups.all(|length| length == first)
    };
    let mut passwords = if looks_grouped { vec![joined, whole] } else { vec![whole, joined] };
    passwords.dedup();
    passwords.retain(|password| !password.is_empty());
    passwords
}

#[cfg(test)]
mod tests {
    use super::*;

    fn passwords(typed: &str) -> Vec<String> {
        typed_passwords(typed).iter().map(|password| password.to_string()).collect()
    }

    #[test]
    fn a_password_works_however_it_was_copied() {
        assert_eq!(passwords("abcdefghijklmnop"), ["abcdefghijklmnop"]);
        for pasted in
            ["abcd efgh ijkl mnop", " abcd\u{a0}efgh\u{a0}ijkl\u{a0}mnop\r\n", "abcd efgh\u{200b} ijkl mnop\u{feff}"]
        {
            assert_eq!(passwords(pasted), ["abcdefghijklmnop", "abcd efgh ijkl mnop"], "{pasted:?}");
        }
        assert_eq!(passwords("abcdefghijklmnop\u{a0}"), ["abcdefghijklmnop"]);
        // Apple's have these, and they belong to them.
        assert_eq!(passwords("abcd-efgh-ijkl-mnop "), ["abcd-efgh-ijkl-mnop"]);
    }

    #[test]
    fn a_password_that_somebody_made_up_stays_as_it_is() {
        assert_eq!(passwords("my old dog Rex"), ["my old dog Rex", "myolddogRex"]);
        assert_eq!(passwords("blåbær🫐"), ["blåbær🫐"]);
        assert!(passwords(" \u{200b}\n").is_empty());
        assert_eq!(typed_name("\u{202a}me@gmail.com\u{202c} "), "me@gmail.com");
    }
}
