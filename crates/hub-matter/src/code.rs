//! The code that comes with a device, printed on it as a QR code and as digits. Whoever knows it can add the device.

use rs_matter::pairing::qr::{CommFlowType, QrPayload};

/// What a code says.
#[derive(Clone, PartialEq, Eq)]
pub struct Code {
    /// The secret that proves that somebody has the device in front of them.
    pub(crate) passcode: u32,
    /// Tells the device apart from others that wait to be added as well.
    pub mark: Mark,
    /// The numbers of who made it and of the product, if the code has them.
    pub made: Option<(u16, u16)>,
    /// It wants something else first, such as the press of a button, which its manual explains.
    pub needs_more: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// From 0 to 4095.
    Whole(u16),
    /// Digits have only room for its first four bits.
    Short(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CodeError {
    #[error("This isn't the code of a Matter device")]
    NotMatter,
    #[error("A digit of the code is wrong")]
    Typo,
}

impl std::fmt::Debug for Code {
    /// Without the secret, so that it doesn't end up in a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Code").field("mark", &self.mark).field("made", &self.made).finish_non_exhaustive()
    }
}

impl Code {
    /// Whether both have the same secret, because both are of the same device.
    pub fn is_of_same_device(&self, other: &Self) -> bool {
        self.passcode == other.passcode
    }

    /// Reads what a QR code says (`MT:…`), or the 11 or 21 digits, with or without spaces and dashes.
    pub fn read(text: &str) -> Result<Self, CodeError> {
        let text = text.trim();
        if text.get(..3).is_some_and(|start| start.eq_ignore_ascii_case("MT:")) {
            // A box with several devices has one QR code for all of them.
            let first = text.split('*').next().unwrap_or(text).to_uppercase();
            let mut buffer = vec![0; first.len()];
            let code = QrPayload::parse(&first, &mut buffer).map_err(|_| CodeError::NotMatter)?;
            let made = (code.vid(), code.pid());
            return Self {
                passcode: code.passcode(),
                mark: Mark::Whole(code.discriminator()),
                made: (made != (0, 0)).then_some(made),
                needs_more: code.comm_flow() != CommFlowType::Standard,
            }
            .check();
        }
        let digits: String = text.chars().filter(char::is_ascii_digit).collect();
        let is_only_digits = text.chars().all(|letter| letter.is_ascii_digit() || " -.".contains(letter));
        if !is_only_digits || !matches!(digits.len(), 11 | 21) {
            return Err(CodeError::NotMatter);
        }
        let code = QrPayload::parse_pairing_code(&digits).map_err(|_| CodeError::Typo)?;
        Self {
            passcode: code.passcode(),
            mark: Mark::Short(code.short_discriminator()),
            made: code.vid_pid(),
            needs_more: code.comm_flow().is_some_and(|flow| flow != CommFlowType::Standard),
        }
        .check()
    }

    /// Some numbers are never used, because people would try them first.
    fn check(self) -> Result<Self, CodeError> {
        let is_easy = matches!(self.passcode, 12_345_678 | 87_654_321) || self.passcode % 11_111_111 == 0;
        if is_easy || self.passcode > 99_999_998 { Err(CodeError::NotMatter) } else { Ok(self) }
    }

    /// Whether this can be the code of a device that says this about itself while it waits to be added.
    pub fn fits(&self, mark: u16, made: Option<(u16, u16)>) -> bool {
        let is_marked = match self.mark {
            Mark::Whole(own) => own == mark,
            Mark::Short(own) => u16::from(own) == mark >> 8,
        };
        // Devices may keep to themselves what they are.
        let same = |(maker, product): (u16, u16), (own_maker, own_product): (u16, u16)| {
            (maker == 0 || maker == own_maker) && (product == 0 || own_product == 0 || product == own_product)
        };
        is_marked && made.zip(self.made).is_none_or(|(made, own)| same(made, own))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The QR code and the digits that the makers of Matter have in their examples.
    const QR: &str = "MT:Y.K9042C00KA0648G00";
    const DIGITS: &str = "3497-011-2332";

    #[test]
    fn reads_both_kinds() {
        let code = Code::read(&format!(" {QR}\n")).unwrap();
        assert_eq!((code.passcode, code.mark, code.made), (20_202_021, Mark::Whole(3840), Some((0xFFF1, 0x8000))));
        assert!(code.fits(3840, None) && code.fits(3840, Some((0xFFF1, 0))) && !code.fits(3841, None));
        assert!(!code.fits(3840, Some((0x1234, 0x8000))), "another maker has the same mark");
        assert_eq!(Code::read(&format!("{QR}*Y.K9042C00KA0648G00")).unwrap(), code, "the first of a box");

        let code = Code::read(DIGITS).unwrap();
        assert_eq!((code.passcode, code.mark, code.made), (20_202_021, Mark::Short(15), None));
        assert!(code.fits(3840, Some((0xFFF1, 0x8000))) && code.fits(4095, None) && !code.fits(255, None));
        assert!(!format!("{code:?}").contains("20202021"));
    }

    #[test]
    fn says_what_is_wrong() {
        assert_eq!(Code::read("3497-011-2333").unwrap_err(), CodeError::Typo);
        for text in ["", "https://example.com", "MT:", "MT:Y.K9042C00KA0648G0é", "123456", "Ünicode", "0000-000-0000"]
        {
            assert!(Code::read(text).is_err(), "{text}");
        }
    }
}
