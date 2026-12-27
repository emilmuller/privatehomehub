use zxcvbn::{Score, zxcvbn};

/// How long a password would hold out against somebody who guesses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Strength {
    Weak,
    Fair,
    Good,
    Strong,
}

impl Strength {
    /// `known` are words an attacker would try first, such as the user's own name.
    pub fn of(password: &str, known: &[&str]) -> Self {
        match zxcvbn(password, known).score() {
            Score::Zero | Score::One => Self::Weak,
            Score::Two => Self::Fair,
            Score::Three => Self::Good,
            _ => Self::Strong,
        }
    }

    pub fn words(self) -> &'static str {
        match self {
            Self::Weak => "Weak. Try a few random words.",
            Self::Fair => "Good. Longer is better.",
            Self::Good => "Strong password.",
            Self::Strong => "Very strong password.",
        }
    }
}

/// What the hub should know about a password that it never sees, see `LoginFinish::is_strong`.
pub(crate) fn is_strong(password: &str, known: &[&str]) -> bool {
    Strength::of(password, known) > Strength::Weak
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_are_judged_by_how_guessable_they_are() {
        assert_eq!(Strength::of("password123", &[]), Strength::Weak);
        assert_eq!(Strength::of("emilmuller", &["emil", "muller"]), Strength::Weak);
        assert_eq!(Strength::of("violin gravel sunday teapot", &[]), Strength::Strong);
    }
}
