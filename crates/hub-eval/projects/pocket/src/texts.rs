//! Everything people read, in both languages. `POCKET_LANGUAGE=no` is Norwegian.

use std::fmt;

use crate::money;

pub enum Text {
    Paid { child: String, amount: i64, has: i64 },
    Spent { child: String, amount: i64, has: i64 },
    Has { child: String, has: i64 },
    NotEnough { child: String, has: i64 },
    NotMoney,
    Broken,
    Help,
}

impl fmt::Display for Text {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        if std::env::var("POCKET_LANGUAGE").is_ok_and(|language| language == "no") {
            self.norwegian(out)
        } else {
            self.english(out)
        }
    }
}

impl Text {
    fn english(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kr = |amount: &i64| format!("{} kr", money::write(*amount, '.'));
        match self {
            Self::Paid { child, amount, has } => write!(out, "{child} got {} and now has {}.", kr(amount), kr(has)),
            Self::Spent { child, amount, has } => write!(out, "{child} spent {} and has {} left.", kr(amount), kr(has)),
            Self::Has { child, has } => write!(out, "{child} has {}.", kr(has)),
            Self::NotEnough { child, has } => write!(out, "{child} only has {}.", kr(has)),
            Self::NotMoney => write!(out, "Write the amount like 50 or 49.90."),
            Self::Broken => write!(out, "The file with the pocket money cannot be read or written."),
            Self::Help => write!(out, "pocket pay <child> <amount>\npocket spend <child> <amount>\npocket show"),
        }
    }

    fn norwegian(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kr = |amount: &i64| format!("{} kr", money::write(*amount, ','));
        match self {
            Self::Paid { child, amount, has } => write!(out, "{child} fikk {} og har nå {}.", kr(amount), kr(has)),
            Self::Spent { child, amount, has } => write!(out, "{child} brukte {} og har {} igjen.", kr(amount), kr(has)),
            Self::Has { child, has } => write!(out, "{child} har {}.", kr(has)),
            Self::NotEnough { child, has } => write!(out, "{child} har bare {}.", kr(has)),
            Self::NotMoney => write!(out, "Skriv beløpet som 50 eller 49,90."),
            Self::Broken => write!(out, "Filen med lommepengene kan ikke leses eller skrives."),
            Self::Help => write!(out, "pocket pay <barn> <beløp>\npocket spend <barn> <beløp>\npocket show"),
        }
    }
}
