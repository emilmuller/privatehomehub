//! Finds the code in a mail that is only there to bring one, such as `482 913` to sign in somewhere. Whoever waits for it
//! gets it on the screen with a button to copy it, in whatever program they are.
//!
//! It goes by the words around a number, in the languages that people here are likely to get such mail in. No AI is
//! asked: somebody waits, and nobody else has to see a code. Rather none than a wrong one, because the mail is there too.

use std::sync::LazyLock;

use regex_lite::Regex;

/// Words that only stand next to such a code. All lists are in small letters.
const SURELY: &str = "\
    verification code, security code, sign-in code, sign in code, signin code, login code, log-in code, log in code, \
    access code, authentication code, authorization code, one-time, one time pass, one time code, single-use code, \
    temporary code, passcode, engangskod, engangspassord, bekreftelseskod, verifiseringskod, sikkerhetskod, \
    innloggingskod, påloggingskod, tilgangskod, engångskod, engångslösenord, verifieringskod, bekräftelsekod, \
    säkerhetskod, inloggningskod, bekræftelseskod, sikkerhedskod, adgangskod, vahvistuskoodi, kertakäyttö, \
    todennuskoodi, staðfestingarkóð, öryggiskóð, bestätigungscode, verifizierungscode, sicherheitscode, einmalcode, \
    einmalpasswort, einmalkennwort, anmeldecode, zugangscode, verificatiecode, beveiligingscode, inlogcode, \
    eenmalige, code de vérification, code de sécurité, code de connexion, code de confirmation, usage unique, código \
    de verificación, código de seguridad, código de acceso, un solo uso, código de verificação, código de segurança, \
    código de acesso, uso único, codice di verifica, codice di sicurezza, codice di accesso, monouso, kod \
    weryfikacyjny, kod bezpieczeństwa, kod jednorazowy, hasło jednorazowe, ověřovací kód, jednorázov, overovací kód, \
    код подтверждения, код безопасности, код для входа, одноразов, код підтвердження, doğrulama kodu, güvenlik kodu, \
    tek kullanımlık, κωδικός επαλήθευσης, κωδικός ασφαλείας, 验证码, 驗證碼, 校验码, 動態密碼, 确认码, 確認コード, 認証コード, 認証番号, ワンタイム, \
    인증번호, 인증 번호, 인증 코드, 인증코드, รหัสยืนยัน, mã xác minh, mã xác nhận, رمز التحقق, קוד אימות, सत्यापन कोड";

/// Words for a code of any kind.
const PERHAPS: &str =
    "code, kod, kóð, kód, código, codigo, codice, код, κωδικ, コード, 代码, 代碼, 코드, รหัส, رمز, קוד, कोड";

/// What a mail says that lets people in somewhere.
const LETS_IN: &str = "\
    sign in, sign-in, signing in, log in, login, log-in, logging in, verify, verif, authentic, confirm your, confirm \
    it, two-factor, two-step, 2-step, logg inn, logge inn, innlogging, pålogging, bekreft, logga in, inloggning, \
    bekräfta, log ind, bekræft, kirjaudu, kirjautu, vahvista, innskrá, anmeld, einlogg, bestätig, inlog, aanmeld, \
    bevestig, connexion, connecter, confirmer, iniciar, inicio de sesión, confirmar, entrar, acced, accesso, \
    conferma, zalogu, logowani, potwierd, přihlá, ověř, вход, войти, подтверд, вхід, увійти, підтверд, giriş, \
    doğrula, σύνδεσ, επαλήθ, 登录, 登錄, 登入, 验证, 驗證, ログイン, サインイン, 認証, 로그인, 인증, đăng nhập, تسجيل, התחבר";

/// Numbers and codes that are for something else.
const ELSE: &str = "\
    order n, order #, order id, ordrenummer, ordrenr, bestillingsnummer, ordernummer, bestellnummer, booking, \
    reservation, reservasjon, buchung, tracking, sporings, sendungs, postal code, postcode, post code, postnummer, \
    postnr, zip code, postleitzahl, code postal, código postal, qr code, qr-code, qr-kode, barcode, strekkode, \
    source code, area code, country code, landskode, dress code, account number, kontonummer, customer number, \
    kundenummer, kundennummer, invoice, faktura, rechnung, iban, swift, phone, telefon, error code, feilkode";

/// A mail with one of them brings a code for the shop.
const CHEAPER: &str = "\
    discount, rabat, promo, coupon, kupong, kupon, gutschein, voucher, remise, descuento, desconto, sconto, korting, \
    alennus, zniżk, скидк, indirim, 割引, 优惠, 折扣, gift card, gavekort, presentkort, geschenkkarte, % off";

/// What stands beside an amount, besides signs.
const MONEY: &str =
    "kr, nok, sek, dkk, isk, usd, eur, euro, euros, gbp, chf, pln, zł, kč, czk, rub, uah, jpy, cny, krw, inr";

/// How far down in a mail a code can be. Below that are the words that stand under every mail of a company.
const LINES: usize = 40;

/// The code that a mail brings, as people have to type it.
pub fn code_in(subject: &str, body: &str) -> Option<String> {
    let words = crate::text::only_words(body);
    let lines: Vec<&str> =
        std::iter::once(subject).chain(words.lines()).map(str::trim).filter(|l| !l.is_empty()).collect();
    let lines = &lines[..lines.len().min(LINES)];
    let small: Vec<String> = lines.iter().map(|line| line.to_lowercase()).collect();
    let anywhere = |words: &str| small.iter().any(|line| has(line, words));
    // Mail about something to pay is about more than a code.
    let is_in_mail = anywhere(LETS_IN) && !anywhere(CHEAPER) && !lines.iter().any(|line| has_price(line));
    // How surely the words of a line are about such a code.
    let about: Vec<u8> = small
        .iter()
        .map(|line| match () {
            _ if has(line, ELSE) || has(line, CHEAPER) => 0,
            _ if has(line, SURELY) || is_word_in(line, &["otp"]) => 2,
            _ if is_in_mail && (has(line, PERHAPS) || is_word_in(line, &["pin"])) => 1,
            _ => 0,
        })
        .collect();
    let mut best: Option<(u8, String)> = None;
    for (at, line) in lines.iter().enumerate() {
        if has(&small[at], ELSE) {
            continue;
        }
        // Most mails say what comes and then the code, on a line of its own.
        let near = [(at, 3), (at.wrapping_sub(1), 2), (at.wrapping_sub(2), 2), (at + 1, 1)];
        let Some((sure, close)) = near
            .into_iter()
            .filter_map(|(at, close)| Some((*about.get(at).filter(|sure| **sure > 0)?, close)))
            .max_by_key(|(sure, close)| (*close, *sure))
        else {
            continue;
        };
        for Token { code, is_alone, is_number } in tokens(line) {
            // Words such as WINDOWS11 look like a code too.
            if !is_number && sure < 2 && !is_alone && !(code.contains('-') && close == 3) {
                continue;
            }
            let points = close * 2 + sure + if is_alone { 3 } else { 0 } + u8::from(code.len() == 6);
            if best.as_ref().is_none_or(|(most, _)| points > *most) {
                best = Some((points, code));
            }
        }
    }
    best.map(|(_, code)| code)
}

fn has(line: &str, words: &str) -> bool {
    words.split(", ").any(|word| line.contains(word))
}

fn is_word_in(line: &str, words: &[&str]) -> bool {
    line.split(|c: char| !c.is_alphanumeric()).any(|word| words.contains(&word))
}

/// What looks like a code.
struct Token {
    code: String,
    is_alone: bool,
    is_number: bool,
}

static PIECE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[0-9A-Za-z]+(?:[-–][0-9A-Za-z]+)*").expect("the pattern is right"));

fn tokens(line: &str) -> Vec<Token> {
    let pieces: Vec<_> = PIECE.find_iter(line).collect();
    let is_number = |at: usize| pieces.get(at).is_some_and(|piece| piece.as_str().bytes().all(|c| c.is_ascii_digit()));
    let mut found = vec![];
    let mut at = 0;
    while at < pieces.len() {
        // Such as `482 913`, but not the groups of an amount or of a phone number.
        let mut end = at + 1;
        while is_number(at)
            && is_number(end)
            && matches!(&line[pieces[end - 1].end()..pieces[end].start()], " " | "\u{a0}" | "\u{202f}" | "\u{2009}")
        {
            end += 1;
        }
        let parts: Vec<&str> = pieces[at..end].iter().map(|piece| piece.as_str()).collect();
        let (before, after) = (&line[..pieces[at].start()], &line[pieces[end - 1].end()..]);
        let is_free = stands_free(before, after) && !is_price(before, after);
        if let Some(code) = code_of(&parts).filter(|_| is_free) {
            let is_alone = ![before, after].iter().any(|rest| rest.chars().any(char::is_alphanumeric));
            found.push(Token { is_number: code.bytes().all(|c| c.is_ascii_digit()), code, is_alone });
        }
        at = end;
    }
    found
}

/// Whether what is around a number makes it an amount, or a share.
fn is_price(before: &str, after: &str) -> bool {
    const SIGNS: [char; 6] = ['%', '€', '$', '£', '¥', '₽'];
    let is_money = |word: Option<&str>| word.is_some_and(|word| MONEY.split(", ").any(|money| word == money));
    let (before, after) = (before.trim_end().to_lowercase(), after.trim_start().to_lowercase());
    before.ends_with(SIGNS)
        || after.starts_with(SIGNS)
        || is_money(before.rsplit(|c: char| !c.is_alphabetic()).next())
        || is_money(after.split(|c: char| !c.is_alphabetic()).next())
}

fn has_price(line: &str) -> bool {
    let is_number = |word: &str| word.bytes().all(|c| c.is_ascii_digit());
    PIECE.find_iter(line).any(|it| is_number(it.as_str()) && is_price(&line[..it.start()], &line[it.end()..]))
}

/// Whether what is around it does not make it a part of something else, such as an address, a date, a time or an amount.
fn stands_free(before: &str, after: &str) -> bool {
    let (mut before, mut after) = (before.chars().rev(), after.chars());
    let joins = |c: char, beyond: Option<char>| match c {
        '.' | ',' | ':' | '\'' | '’' => beyond.is_some_and(|c| c.is_ascii_alphanumeric()),
        '/' | '\\' | '@' | '=' | '&' | '_' | '+' | '-' => true,
        // A letter such as `é` belongs to the word, but Chinese has no spaces.
        c => c.is_lowercase() || c.is_uppercase(),
    };
    let front = before.next().is_none_or(|c| {
        let beyond = before.next();
        // `code:482913` is one, and `10:30` is a time.
        !joins(c, beyond.filter(|b| c != ':' || b.is_ascii_digit()))
    });
    front && after.next().is_none_or(|c| !joins(c, after.next()))
}

fn code_of(parts: &[&str]) -> Option<String> {
    if let [_, _, ..] = parts {
        let long = parts[0].len();
        let is_even = parts.iter().all(|part| part.len() == long);
        let fits = matches!((long, parts.len()), (3 | 4, 2) | (2, 3) | (1, 4..=8));
        return (is_even && fits).then(|| parts.concat());
    }
    let is_digits = |word: &str| word.bytes().all(|c| c.is_ascii_digit());
    let is_mixed = |word: &str| {
        word.bytes().any(|c| c.is_ascii_digit()) && word.bytes().all(|c| c.is_ascii_digit() || c.is_ascii_uppercase())
    };
    let word = parts[0].replace('–', "-");
    let halves: Vec<&str> = word.split('-').collect();
    match halves.as_slice() {
        // A number like 2026 is a year.
        [one] if is_digits(one) => ((4..=8).contains(&one.len())
            && !(one.len() == 4 && (one.starts_with("19") || one.starts_with("20"))))
        .then(|| one.to_string()),
        [one] => ((5..=10).contains(&one.len()) && is_mixed(one)).then(|| one.to_string()),
        // The first letters say whose code it is, such as `G-482913`. The page has them already.
        [whose, one] if whose.len() < 3 && !is_digits(whose) && is_digits(one) => {
            (4..=8).contains(&one.len()).then(|| one.to_string())
        }
        [one, other] if is_digits(one) && is_digits(other) => {
            (one.len() == other.len() && matches!(one.len(), 3 | 4)).then(|| format!("{one}{other}"))
        }
        [first, ..] => {
            let is_even = halves.len() < 4 && halves.iter().all(|half| half.len() == first.len());
            (is_even && (3..=5).contains(&first.len()) && is_mixed(&halves.concat())).then_some(word.clone())
        }
        [] => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_code_of_a_mail_that_brings_one() {
        for (subject, body, code) in [
            ("482913 is your verification code", "Enter it to continue.", "482913"),
            ("Your sign-in code", "Hi Bob,\n\n**482 913**\n\nIt expires in 10 minutes.", "482913"),
            ("Sign in to Nordlys", "Here is your code:\n\n# 7319\n\n© 2026 Nordlys AS, Storgata 1, 0155 Oslo", "7319"),
            ("G-482913 er bekreftelseskoden din", "Ikke gi den til noen.", "482913"),
            ("Logg inn på Nettby", "Koden din er 48291. Den varer til 10:30.", "48291"),
            (
                "Engangskode",
                "Bruk koden under for å logge inn.\n\n| 4 | 8 | 2 | 9 | 1 | 3 |\n|---|---|---|---|---|---|",
                "482913",
            ),
            ("Your account: Access from new computer", "Here is the login code you need:\n\nR4T7K", "R4T7K"),
            ("Slate confirmation code: B7K-9QT", "Enter it to sign in.", "B7K-9QT"),
            ("Anmeldung", "Ihr Bestätigungscode lautet: 482-913. Rufen Sie uns an: +49 30 901820", "482913"),
            ("Votre connexion", "Votre code est\n\n77 31 90\n\nUne question ? 01 42 68 53 00", "773190"),
            ("登录验证", "您的验证码是482913，10分钟内有效。", "482913"),
            ("認証コード", "認証コード：482913", "482913"),
            ("Код подтверждения", "Ваш код: 4829", "4829"),
            ("Weather login", "Your code is 482913.\n\n@weather.example #482913", "482913"),
        ] {
            assert_eq!(code_in(subject, body).as_deref(), Some(code), "{subject}");
        }
    }

    #[test]
    fn does_not_take_other_numbers_for_one() {
        for (subject, body) in [
            ("Winter sale", "Sign in and use code SUMMER20 for a 20% discount.\n\nSAVE2026"),
            ("Your order 48291377 is on its way", "Order number: 48291377\n\nLog in to see the tracking code 7319482"),
            ("Your electricity invoice", "1,284 kr to pay by 14.01.2027. KID 4829137. Log in with your code."),
            ("Reservation confirmed", "Your booking code is HMX4K2. Sign in to change it."),
            ("Security alert", "Somebody signed in on 24 December 2026 at 10:30. Call 22334455 if it was not you."),
            ("Your security code was changed", "If that was not you, call us at +47 22 33 44 55."),
            ("Minutes from the street meeting", "Snow is cleared in turns, and the code for the gate is still 4829."),
            (
                "New sign-in",
                "The verification code page is https://example.com/verify?code=482913 and it costs 1284 kr",
            ),
        ] {
            assert_eq!(code_in(subject, body), None, "{subject}");
        }
    }
}
