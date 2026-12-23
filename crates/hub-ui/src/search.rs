use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// Text as it is compared when people search: without big letters and accents, so that "jaipur" and "sao paulo" are
/// found however they are written.
pub fn search_key(text: &str) -> String {
    let mut key = String::with_capacity(text.len());
    for letter in text.nfd().filter(|letter| !is_combining_mark(*letter)).flat_map(char::to_lowercase) {
        match letter {
            'ø' => key.push('o'),
            'æ' => key.push_str("ae"),
            'œ' => key.push_str("oe"),
            'ß' => key.push_str("ss"),
            'ł' => key.push('l'),
            'đ' | 'ð' => key.push('d'),
            'þ' => key.push_str("th"),
            'ı' => key.push('i'),
            '’' | 'ʻ' => key.push('\''),
            letter => key.push(letter),
        }
    }
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accents_do_not_matter() {
        for (written, wanted) in
            [("Rājasthān", "rajasthan"), ("São Paulo", "sao paulo"), ("Østfold", "ostfold"), ("İstanbul", "istanbul")]
        {
            assert_eq!(search_key(written), wanted);
        }
    }
}
