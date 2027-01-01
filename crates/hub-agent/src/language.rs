//! Whether people write in English. The instructions of the AI are in English, and small models answer in the language of
//! their instructions, whatever these say about it. Only a sentence right at the end of the question keeps them from it,
//! and that must not be there when people do write in English.

/// Words that are in almost every English sentence, and in hardly any of another language.
const COMMON: &[&str] = &[
    "a", "about", "after", "again", "all", "and", "any", "are", "back", "be", "been", "before", "but", "by", "can",
    "could", "did", "do", "does", "every", "from", "get", "had", "has", "have", "he", "here", "how", "i", "if", "is",
    "it", "its", "just", "know", "last", "like", "my", "need", "needs", "new", "next", "no", "not", "now", "of", "on",
    "one", "our", "out", "she", "should", "so", "some", "than", "that", "the", "their", "them", "then", "there",
    "they", "this", "to", "was", "we", "were", "what", "when", "where", "which", "who", "why", "with", "would", "yes",
    "you", "your",
];

/// Fewer words say too little.
const FEWEST: usize = 5;

/// Whether a text is clearly in another language than English. If in doubt, it is not.
pub(crate) fn is_not_english(text: &str) -> bool {
    let letters = || text.chars().filter(|sign| sign.is_alphabetic());
    let latin = letters().filter(|sign| *sign < '\u{250}').count();
    if latin * 2 < letters().count() {
        return true;
    }
    let text = text.to_lowercase();
    let words = text.split(|sign: char| !sign.is_alphabetic()).filter(|word| !word.is_empty());
    let (mut all, mut common) = (0, 0);
    for word in words {
        all += 1;
        common += usize::from(COMMON.contains(&word));
    }
    all >= FEWEST && common * 8 < all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_is_told_from_other_languages() {
        for other in [
            "Hvor er stjerneskrutrekkeren? Den ligger alltid i skuffen under stekeovnen",
            "er du på bussen? ja, ti minutter til. bare basilikum. Leo må ha regulering fra høsten",
            "Bilen skal på EU-kontroll i mars hos Bilverksted Øst",
            "Wo ist der Schlüssel für das Fahrrad? Er hängt im Keller hinter der Heizung",
            "Où est la clé du garage ? Elle est dans le tiroir de la cuisine",
            "¿Dónde están las llaves del coche? Están en el cajón de la cocina",
            "Waar is de sleutel van de schuur? Die hangt achter de ketel in de keuken",
            "Var är nyckeln till cykeln? Den hänger på kroken bakom pannan",
            "鍵は引き出しの中です",
            "Ключи в ящике",
        ] {
            assert!(is_not_english(other), "{other}");
        }
        for english in [
            "Where do we keep the fuses? In the blue tin on top of the meter cupboard",
            "What size are Ida's skates? 31, but they are getting tight",
            "Can we get a dog? Please please please Maybe one day, sweetheart",
            "Leo needs new boots, size 35",
            "Emma is vegetarian",
            "Gone running, back at seven",
            "Tannlegen",
            "4471",
            "",
        ] {
            assert!(!is_not_english(english), "{english}");
        }
    }
}
