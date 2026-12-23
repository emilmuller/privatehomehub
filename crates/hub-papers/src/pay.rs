//! Amounts and the numbers to pay to. Such numbers have a digit that is worked out from the others, so a digit that was
//! read wrong gives itself away.

use crate::form::Amount;

/// Such as "1 250,50 kr" where people write it like that. Empty if it is no number.
pub fn shown(amount: &Amount) -> Option<String> {
    let (whole, cents) = amount.value.trim().split_once('.').unwrap_or((amount.value.trim(), ""));
    let is_number = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
    if whole.is_empty() || !is_number(whole) || !is_number(cents) || cents.len() > 2 {
        return None;
    }
    let cents = if cents.bytes().all(|byte| byte == b'0') { String::new() } else { format!("{cents:0<2}") };
    let currency = amount.currency.trim().to_uppercase();
    let nordic = ["NOK", "SEK", "DKK"].contains(&currency.as_str());
    let (thousands, point) = if nordic { ("\u{a0}", ",") } else { (",", ".") };
    let mut number = String::new();
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index).is_multiple_of(3) {
            number += thousands;
        }
        number.push(digit);
    }
    if !cents.is_empty() {
        number = format!("{number}{point}{cents}");
    }
    Some(match currency.as_str() {
        _ if nordic => format!("{number}\u{a0}kr"),
        "EUR" => format!("€{number}"),
        "GBP" => format!("£{number}"),
        "USD" => format!("${number}"),
        "" => number,
        other => format!("{number}\u{a0}{other}"),
    })
}

/// What somebody should compare with the letter before paying.
pub fn doubt(amount: &Amount) -> Option<String> {
    let account = plain(&amount.account);
    let wrong_account = if account.starts_with(|c: char| c.is_ascii_alphabetic()) {
        !iban(&account)
    } else {
        // Only Norwegian account numbers have eleven digits and check themselves in this way.
        amount.currency.eq_ignore_ascii_case("NOK") && !account.is_empty() && !(account.len() == 11 && mod11(&account))
    };
    if wrong_account {
        return Some("Compare the account number with the letter, a digit seems to be wrong".into());
    }
    let reference = plain(&amount.reference);
    let is_kid = account.len() == 11 && reference.len() >= 2 && reference.bytes().all(|byte| byte.is_ascii_digit());
    if is_kid && !mod10(&reference) && !mod11(&reference) {
        return Some("Compare the KID with the letter, a digit seems to be wrong".into());
    }
    None
}

fn plain(number: &str) -> String {
    number.chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

fn digits(number: &str) -> Option<Vec<u32>> {
    number.chars().map(|c| c.to_digit(10)).collect()
}

fn mod10(number: &str) -> bool {
    let Some(digits) = digits(number) else { return false };
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(index, digit)| if index % 2 == 1 { digit * 2 / 10 + digit * 2 % 10 } else { *digit })
        .sum();
    sum.is_multiple_of(10)
}

fn mod11(number: &str) -> bool {
    let Some(digits) = digits(number) else { return false };
    let sum: u32 =
        digits.iter().rev().enumerate().map(|(i, digit)| digit * if i == 0 { 1 } else { (i as u32 - 1) % 6 + 2 }).sum();
    sum.is_multiple_of(11)
}

fn iban(number: &str) -> bool {
    if !(15..=34).contains(&number.len()) {
        return false;
    }
    let (start, rest) = number.split_at(4);
    let rest = rest.chars().chain(start.chars()).filter_map(|c| c.to_digit(36));
    let left = rest.fold(0u32, |left, digit| if digit > 9 { left * 100 + digit } else { left * 10 + digit } % 97);
    left == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn amount(value: &str, currency: &str, account: &str, reference: &str) -> Amount {
        let [value, currency, account, reference] = [value, currency, account, reference].map(String::from);
        Amount { value, currency, account, reference }
    }

    #[test]
    fn amounts_look_as_people_write_them() {
        let shown = |value, currency| shown(&amount(value, currency, "", "")).unwrap().replace('\u{a0}', " ");
        assert_eq!(shown("1250.00", "NOK"), "1 250 kr");
        assert_eq!(shown("1250.5", "nok"), "1 250,50 kr");
        assert_eq!(shown("1234567.89", "USD"), "$1,234,567.89");
        assert_eq!(shown("90", "CHF"), "90 CHF");
        assert!(super::shown(&amount("about 100", "NOK", "", "")).is_none());
    }

    #[test]
    fn a_wrong_digit_is_noticed() {
        let ok = |account, reference| doubt(&amount("1", "NOK", account, reference)).is_none();
        assert!(ok("8601 11 17947", "2345676"));
        assert!(!ok("8601 11 17948", "2345676"));
        assert!(!ok("8601 11 17947", "2345677"));
        assert!(ok("NO93 8601 1117 947", ""));
        assert!(!ok("NO93 8601 1117 974", ""));
        assert!(ok("", ""));
    }
}
