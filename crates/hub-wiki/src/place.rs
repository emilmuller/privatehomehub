//! Texts whose order is the order of the lines of a page. There is always room for another one between any two, so a new
//! line changes nothing about the others.

/// The letters in their order.
const LETTERS: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const MOST: usize = LETTERS.len();

/// A text that comes after `before` and in front of `after`. It never ends with the first letter, because nothing would
/// fit in front of it.
pub fn between(before: Option<&str>, after: Option<&str>) -> String {
    let number = |letter: u8| LETTERS.iter().position(|known| *known == letter).unwrap_or(0);
    let before: Vec<usize> = before.unwrap_or_default().bytes().map(number).collect();
    let mut after: Option<Vec<usize>> = after.map(|after| after.bytes().map(number).collect());
    let mut place = Vec::new();
    for at in 0.. {
        let low = before.get(at).copied().unwrap_or(0);
        let high = after.as_ref().map_or(MOST, |after| after.get(at).copied().unwrap_or(0));
        if high.saturating_sub(low) > 1 {
            // At the end of a page there is no need to go to the middle, because most lines are added there.
            let is_last = after.is_none() && low + 1 < MOST;
            place.push(if is_last { low + 1 } else { low.midpoint(high) });
            break;
        }
        place.push(low);
        if high > low {
            // Whatever follows is in front of `after` already.
            after = None;
        }
    }
    place.into_iter().map(|number| char::from(LETTERS[number])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_is_always_room() {
        let mut places = vec![between(None, None)];
        // The same steps in every run, all over the place.
        let mut at: usize = 7;
        for _ in 0..3000 {
            at = (at * 7919 + 13) % (places.len() + 1);
            let before = at.checked_sub(1).map(|before| places[before].clone());
            let new = between(before.as_deref(), places.get(at).map(String::as_str));
            assert!(before.is_none_or(|before| before < new) && places.get(at).is_none_or(|after| new < *after));
            places.insert(at, new);
        }
        let first = places[0].clone();
        assert!(between(None, Some(&first)) < first);
    }

    #[test]
    fn it_stays_short_at_the_end() {
        let mut last = between(None, None);
        for _ in 0..1000 {
            last = between(Some(&last), None);
        }
        assert!(last.len() < 30, "{last}");
    }
}
