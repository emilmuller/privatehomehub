//! Special days of many cultures, each described by a rule instead of a list of dates.

use std::sync::LazyLock;

use hub_protocol::calendar::{
    Anchor, Church, CulturalCalendar, DayRule, MonthDay, MoonPhase, Shift, SpecialDay as SpecialDayInfo, SunTurn,
};
use jiff::{
    ToSpan,
    civil::{Date, Weekday},
    tz::TimeZone,
};

use crate::rule_days;

#[derive(Debug, Clone)]
pub struct SpecialDay {
    pub id: &'static str,
    /// The first is the usual one. The others are understood too when somebody types them.
    pub names: &'static [&'static str],
    pub tradition: &'static str,
    pub about: &'static str,
    pub rule: DayRule,
    pub days: u8,
    pub from_evening_before: bool,
    pub approximate: bool,
}

impl SpecialDay {
    pub fn name(&self) -> &'static str {
        self.names[0]
    }

    /// One emoji that people know it by, if there is one.
    pub fn icon(&self) -> Option<&'static str> {
        Some(match self.id {
            "full-moon" => "🌕",
            "new-moon" => "🌑",
            "first-quarter" => "🌓",
            "last-quarter" => "🌗",
            "march-equinox" | "june-solstice" | "september-equinox" | "december-solstice" => "🌞",
            "clocks-forward" | "clocks-back" => "🕰️",
            "epiphany" => "👑",
            "candlemas" | "advent-1" | "advent-2" | "advent-3" | "advent-4" | "all-souls" => "🕯️",
            "shrove-tuesday" => "🥞",
            "palm-sunday" => "🌿",
            "easter-sunday" | "orthodox-easter" => "🐣",
            "easter-monday" => "🥚",
            "pentecost" | "whit-monday" | "orthodox-pentecost" => "🕊️",
            "st-martin" => "🏮",
            "st-nicholas" => "🎅",
            "christmas-eve" | "christmas-day" | "orthodox-christmas" => "🎄",
            "purim" => "🎭",
            "passover" => "🫓",
            "lag-baomer" => "🔥",
            "shavuot" | "simchat-torah" => "📜",
            "rosh-hashanah" => "🍎",
            "yom-kippur" => "🕍",
            "sukkot" => "🍋",
            "hanukkah" => "🕎",
            "tu-bishvat" => "🌳",
            "islamic-new-year" | "mawlid" | "ramadan" | "laylat-al-qadr" | "eid-al-fitr" => "🌙",
            "arafat" | "eid-al-adha" => "🕋",
            "lunar-new-year" => "🧧",
            "lantern-festival" => "🏮",
            "dragon-boat" => "🐉",
            "qixi" => "🌌",
            "mid-autumn" => "🥮",
            "seollal" | "chuseok" => "🎑",
            "diwali" => "🪔",
            "holi" => "🎨",
            "vesak" => "🪷",
            "nowruz" => "🌷",
            "sizdah-bedar" => "🧺",
            "leap-day" => "🐸",
            "sankt-hans" | "walpurgis" => "🔥",
            "black-friday" => "🛍️",
            "pi-day" => "🥧",
            "friendship-day" => "🤗",
            "lucia" => "🕯️",
            "new-years-day" => "🎉",
            "new-years-eve" => "🎆",
            "mothers-day" | "mothers-day-norway" | "mothers-day-sweden" | "mothering-sunday" => "💐",
            "fathers-day" | "fathers-day-nordic" => "👔",
            "halloween" => "🎃",
            "valentines-day" => "❤️",
            "thanksgiving" => "🦃",
            "april-fools" => "🃏",
            "star-wars-day" => "🚀",
            "clean-monday" => "🪁",
            "double-ninth" => "⛰️",
            "ghost-festival" => "🏮",
            "yalda" => "🍉",
            "nayrouz" => "🌴",
            "enkutatash" | "meskel" | "midsummer-eve" => "🌼",
            _ => return None,
        })
    }

    /// Everything about it, with the next few times it starts from a day on.
    pub fn info(&self, from: Date, zone: &TimeZone) -> SpecialDayInfo {
        // Up to six years, because the 29th of February and leap months are rare.
        let to = from.checked_add(6.years()).unwrap_or(Date::MAX);
        SpecialDayInfo {
            id: self.id.into(),
            name: self.name().into(),
            tradition: self.tradition.into(),
            about: self.about.into(),
            icon: self.icon().map(Into::into),
            rule: self.rule.clone(),
            days: self.days,
            from_evening_before: self.from_evening_before,
            approximate: self.approximate,
            next: rule_days(&self.rule, from, to, zone).into_iter().take(3).map(|found| found.day).collect(),
        }
    }
}

pub fn all() -> &'static [SpecialDay] {
    &CATALOGUE
}

pub fn get(id: &str) -> Option<&'static SpecialDay> {
    CATALOGUE.iter().find(|day| day.id == id)
}

/// Finds a day by any of its names, however it is capitalised.
pub fn by_name(name: &str) -> Option<&'static SpecialDay> {
    CATALOGUE.iter().find(|day| day.names.iter().any(|known| known.eq_ignore_ascii_case(name)))
}

/// The days whose names are in a text, however they are spaced and punctuated.
pub(crate) fn mentioned(text: &str) -> Vec<&'static SpecialDay> {
    let plain =
        |text: &str| text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let text = plain(text);
    CATALOGUE.iter().filter(|day| day.names.iter().any(|name| text.contains(&plain(name)))).collect()
}

fn day(
    id: &'static str,
    names: &'static [&'static str],
    tradition: &'static str,
    rule: impl Into<DayRule>,
    about: &'static str,
) -> SpecialDay {
    let rule = rule.into();
    // Days in these calendars begin at sunset, and Islamic months when somebody sees the new moon.
    let calendar = match &rule.anchor {
        Anchor::Cultural { calendar, .. } => Some(*calendar),
        _ => None,
    };
    SpecialDay {
        id,
        names,
        tradition,
        about,
        rule,
        days: 1,
        from_evening_before: matches!(calendar, Some(CulturalCalendar::Hebrew | CulturalCalendar::Islamic)),
        approximate: calendar == Some(CulturalCalendar::Islamic),
    }
}

impl SpecialDay {
    fn lasting(self, days: u8) -> Self {
        Self { days, ..self }
    }

    fn approximate(self) -> Self {
        Self { approximate: true, ..self }
    }
}

struct Rule(Anchor);

impl From<Rule> for DayRule {
    fn from(rule: Rule) -> Self {
        DayRule { anchor: rule.0, shifts: vec![] }
    }
}

fn shifted(rule: impl Into<DayRule>, shift: Shift) -> DayRule {
    let mut rule = rule.into();
    rule.shifts.push(shift);
    rule
}

fn on(month: i8, day: i8) -> Rule {
    Rule(Anchor::Date { month, day })
}

/// The first such weekday on a date or after it. The third Sunday of June is the first from the 15th.
fn first(weekday: Weekday, month: i8, day: i8) -> DayRule {
    shifted(on(month, day), Shift::Weekday { weekday, before: false, strictly: false })
}

/// The last such weekday on a date or before it.
fn last(weekday: Weekday, month: i8, day: i8) -> DayRule {
    shifted(on(month, day), Shift::Weekday { weekday, before: true, strictly: false })
}

fn plus(days: i32, rule: impl Into<DayRule>) -> DayRule {
    shifted(rule, Shift::Days { days })
}

fn easter(days: i32) -> DayRule {
    let rule = Rule(Anchor::Easter { church: Church::Western });
    if days == 0 { rule.into() } else { plus(days, rule) }
}

fn orthodox_easter(days: i32) -> DayRule {
    let rule = Rule(Anchor::Easter { church: Church::Orthodox });
    if days == 0 { rule.into() } else { plus(days, rule) }
}

fn cultural(calendar: CulturalCalendar, month: i8, day: i8) -> Rule {
    Rule(Anchor::Cultural { calendar, month: month.to_string(), day })
}

/// Months are counted from Tishri, as in RFC 7529: Kislev is 3, Shevat 5, Adar 6, Nisan 7 and Av 11.
fn hebrew(month: i8, day: i8) -> Rule {
    cultural(CulturalCalendar::Hebrew, month, day)
}

fn islamic(month: i8, day: i8) -> Rule {
    cultural(CulturalCalendar::Islamic, month, day)
}

fn chinese(month: i8, day: i8) -> Rule {
    cultural(CulturalCalendar::Chinese, month, day)
}

fn moon(phase: MoonPhase) -> Rule {
    Rule(Anchor::Moon { phase, from: None, time_zone: None })
}

fn first_moon(phase: MoonPhase, month: i8, day: i8, zone: &str) -> Rule {
    Rule(Anchor::Moon { phase, from: Some(MonthDay { month, day }), time_zone: Some(zone.into()) })
}

fn sun(turn: SunTurn) -> Rule {
    Rule(Anchor::Sun { turn, time_zone: None })
}

const INDIA: &str = "Asia/Kolkata";

static CATALOGUE: LazyLock<Vec<SpecialDay>> = LazyLock::new(|| {
    use Weekday::*;
    let sky = "Moon and sun";
    let christian = "Christian";
    let orthodox = "Orthodox Christian";
    let jewish = "Jewish";
    let islam = "Islamic";
    let east_asia = "East Asian";
    let hindu = "Hindu";
    let buddhist = "Buddhist";
    let persian = "Persian";
    let africa = "Ethiopian and Coptic";
    let nordic = "Nordic";
    let family = "Family and fun";
    vec![
        day("full-moon", &["Full moon"], sky, moon(MoonPhase::Full), "The moon is fully lit and up all night."),
        day("new-moon", &["New moon"], sky, moon(MoonPhase::New), "The moon is dark, the best nights for stars."),
        day(
            "first-quarter",
            &["First quarter moon", "First quarter"],
            sky,
            moon(MoonPhase::FirstQuarter),
            "Half of the moon is lit, and it is growing.",
        ),
        day(
            "last-quarter",
            &["Last quarter moon", "Last quarter"],
            sky,
            moon(MoonPhase::LastQuarter),
            "Half of the moon is lit, and it is shrinking.",
        ),
        day(
            "march-equinox",
            &["March equinox", "Spring equinox"],
            sky,
            sun(SunTurn::MarchEquinox),
            "Day and night are equally long. Spring begins in the north.",
        ),
        day(
            "june-solstice",
            &["June solstice", "Summer solstice"],
            sky,
            sun(SunTurn::JuneSolstice),
            "The longest day of the year in the north, the shortest in the south.",
        ),
        day(
            "september-equinox",
            &["September equinox", "Autumn equinox", "Fall equinox"],
            sky,
            sun(SunTurn::SeptemberEquinox),
            "Day and night are equally long. Autumn begins in the north.",
        ),
        day(
            "december-solstice",
            &["December solstice", "Winter solstice"],
            sky,
            sun(SunTurn::DecemberSolstice),
            "The shortest day of the year in the north, the longest in the south.",
        ),
        day(
            "clocks-forward",
            &["Clocks go forward"],
            sky,
            Rule(Anchor::ClockChange { forward: true }),
            "Summer time begins where you live, and the night is an hour shorter.",
        ),
        day(
            "clocks-back",
            &["Clocks go back"],
            sky,
            Rule(Anchor::ClockChange { forward: false }),
            "Summer time ends where you live, and the night is an hour longer.",
        ),
        day("epiphany", &["Epiphany", "Three Kings' Day"], christian, on(1, 6), "The wise men visit the child."),
        day("candlemas", &["Candlemas"], christian, on(2, 2), "Forty days after Christmas."),
        day(
            "shrove-tuesday",
            &["Shrove Tuesday", "Mardi Gras", "Pancake Day"],
            christian,
            easter(-47),
            "The last day before Lent, with pancakes or carnival.",
        ),
        day("ash-wednesday", &["Ash Wednesday"], christian, easter(-46), "Lent begins, the forty days before Easter."),
        day("palm-sunday", &["Palm Sunday"], christian, easter(-7), "Holy Week begins."),
        day("maundy-thursday", &["Maundy Thursday", "Holy Thursday"], christian, easter(-3), "The Last Supper."),
        day("good-friday", &["Good Friday"], christian, easter(-2), "The day of the crucifixion."),
        day(
            "easter-sunday",
            &["Easter Sunday", "Easter"],
            christian,
            easter(0),
            "The first Sunday after the first full moon of spring, by the reckoning of the church.",
        ),
        day("easter-monday", &["Easter Monday"], christian, easter(1), "The day after Easter Sunday."),
        day("ascension", &["Ascension Day"], christian, easter(39), "The fortieth day of Easter, a Thursday."),
        day("pentecost", &["Pentecost", "Whit Sunday"], christian, easter(49), "The fiftieth day of Easter."),
        day("whit-monday", &["Whit Monday", "Pentecost Monday"], christian, easter(50), "The day after Pentecost."),
        day("corpus-christi", &["Corpus Christi"], christian, easter(60), "A Catholic feast with processions."),
        day("assumption", &["Assumption of Mary"], christian, on(8, 15), "A Catholic feast of Mary."),
        day("all-saints", &["All Saints' Day"], christian, on(11, 1), "Families visit the graves of their dead."),
        day("all-souls", &["All Souls' Day"], christian, on(11, 2), "Remembers everyone who died."),
        day("st-martin", &["St. Martin's Day"], christian, on(11, 11), "Lantern walks, and goose for dinner."),
        day(
            "advent-1",
            &["First Sunday of Advent", "Advent Sunday"],
            christian,
            plus(-21, last(Sunday, 12, 24)),
            "The first candle, four Sundays before Christmas.",
        ),
        day("advent-2", &["Second Sunday of Advent"], christian, plus(-14, last(Sunday, 12, 24)), "The second candle."),
        day("advent-3", &["Third Sunday of Advent"], christian, plus(-7, last(Sunday, 12, 24)), "The third candle."),
        day("advent-4", &["Fourth Sunday of Advent"], christian, last(Sunday, 12, 24), "The fourth candle."),
        day("st-nicholas", &["St. Nicholas Day"], christian, on(12, 6), "Children find sweets in their boots."),
        day("christmas-eve", &["Christmas Eve"], christian, on(12, 24), "The evening before Christmas."),
        day("christmas-day", &["Christmas Day", "Christmas"], christian, on(12, 25), "The birth of Christ."),
        day(
            "orthodox-christmas",
            &["Orthodox Christmas"],
            orthodox,
            on(1, 7),
            "Christmas for churches that kept the Julian calendar.",
        ),
        day("clean-monday", &["Clean Monday"], orthodox, orthodox_easter(-48), "Great Lent begins."),
        day(
            "orthodox-good-friday",
            &["Orthodox Good Friday"],
            orthodox,
            orthodox_easter(-2),
            "The day of the crucifixion.",
        ),
        day(
            "orthodox-easter",
            &["Orthodox Easter"],
            orthodox,
            orthodox_easter(0),
            "Easter by the older Julian calendar, up to five weeks after the western one.",
        ),
        day(
            "orthodox-pentecost",
            &["Orthodox Pentecost"],
            orthodox,
            orthodox_easter(49),
            "The fiftieth day of Easter.",
        ),
        day("purim", &["Purim"], jewish, hebrew(6, 14), "Costumes, gifts of food and the story of Esther."),
        day("passover", &["Passover", "Pesach"], jewish, hebrew(7, 15), "Remembers the exodus from Egypt.").lasting(8),
        day("lag-baomer", &["Lag BaOmer"], jewish, hebrew(8, 18), "Bonfires on the 33rd day after Passover."),
        day("shavuot", &["Shavuot"], jewish, hebrew(9, 6), "The giving of the Torah.").lasting(2),
        day(
            "tisha-bav",
            &["Tisha B'Av"],
            jewish,
            shifted(hebrew(11, 9), Shift::IfWeekday { weekday: Saturday, days: 1 }),
            "A fast day for the destruction of the temples. Moves to Sunday if it would fall on a Sabbath.",
        ),
        day("rosh-hashanah", &["Rosh Hashanah", "Jewish New Year"], jewish, hebrew(1, 1), "The Jewish New Year.")
            .lasting(2),
        day("yom-kippur", &["Yom Kippur"], jewish, hebrew(1, 10), "The Day of Atonement, the holiest of the year."),
        day("sukkot", &["Sukkot"], jewish, hebrew(1, 15), "The Feast of Booths.").lasting(7),
        day(
            "simchat-torah",
            &["Simchat Torah"],
            jewish,
            hebrew(1, 23),
            "The yearly reading of the Torah starts again. A day earlier in Israel.",
        ),
        day("hanukkah", &["Hanukkah", "Chanukah"], jewish, hebrew(3, 25), "The Festival of Lights.").lasting(8),
        day("tu-bishvat", &["Tu BiShvat"], jewish, hebrew(5, 15), "The New Year of the trees."),
        day("islamic-new-year", &["Islamic New Year"], islam, islamic(1, 1), "The first day of Muharram."),
        day("ashura", &["Ashura"], islam, islamic(1, 10), "A day of fasting, and of mourning for Shia Muslims."),
        day("mawlid", &["Mawlid"], islam, islamic(3, 12), "The birthday of the prophet Muhammad."),
        day("ramadan", &["Ramadan"], islam, islamic(9, 1), "The month of fasting from dawn to sunset.").lasting(29),
        day("laylat-al-qadr", &["Laylat al-Qadr"], islam, islamic(9, 27), "The Night of Power."),
        day("eid-al-fitr", &["Eid al-Fitr", "Eid"], islam, islamic(10, 1), "The feast at the end of Ramadan.")
            .lasting(3),
        day("arafat", &["Day of Arafah"], islam, islamic(12, 9), "The high point of the pilgrimage to Mecca."),
        day("eid-al-adha", &["Eid al-Adha"], islam, islamic(12, 10), "The Feast of Sacrifice.").lasting(4),
        day(
            "lunar-new-year",
            &["Lunar New Year", "Chinese New Year", "Tet"],
            east_asia,
            chinese(1, 1),
            "The Spring Festival. The most important family feast in much of Asia.",
        ),
        day("lantern-festival", &["Lantern Festival"], east_asia, chinese(1, 15), "The first full moon of the year."),
        day("dragon-boat", &["Dragon Boat Festival"], east_asia, chinese(5, 5), "Boat races and sticky rice."),
        day("qixi", &["Qixi"], east_asia, chinese(7, 7), "The Chinese Valentine's Day."),
        day("ghost-festival", &["Ghost Festival"], east_asia, chinese(7, 15), "Food and paper gifts for ancestors."),
        day(
            "mid-autumn",
            &["Mid-Autumn Festival", "Moon Festival"],
            east_asia,
            chinese(8, 15),
            "Mooncakes under the harvest moon.",
        ),
        day("double-ninth", &["Double Ninth Festival"], east_asia, chinese(9, 9), "A day for hikes and grandparents."),
        day(
            "seollal",
            &["Seollal", "Korean New Year"],
            east_asia,
            cultural(CulturalCalendar::Korean, 1, 1),
            "The Korean New Year.",
        ),
        day(
            "chuseok",
            &["Chuseok"],
            east_asia,
            cultural(CulturalCalendar::Korean, 8, 15),
            "The Korean harvest festival.",
        ),
        // The new moon of Kartika. Diwali is the evening when the moon is already dark after sunset, so a new moon
        // before about 18:30 in India counts for the evening before. This offset moves midnight to that moment.
        day(
            "diwali",
            &["Diwali", "Deepavali"],
            hindu,
            first_moon(MoonPhase::New, 10, 16, "-13:00"),
            "The Festival of Lights, on the darkest night of autumn.",
        )
        .approximate(),
        day(
            "holi",
            &["Holi"],
            hindu,
            plus(1, first_moon(MoonPhase::Full, 2, 28, "-13:00")),
            "The festival of colors, the day after the last full moon of winter.",
        )
        .approximate(),
        day(
            "vesak",
            &["Vesak", "Buddha Day"],
            buddhist,
            first_moon(MoonPhase::Full, 4, 30, INDIA),
            "The birth, enlightenment and death of the Buddha, on the full moon of May.",
        )
        .approximate(),
        day(
            "nowruz",
            &["Nowruz", "Persian New Year"],
            persian,
            cultural(CulturalCalendar::Persian, 1, 1),
            "The Persian New Year, at the moment spring begins.",
        ),
        day(
            "sizdah-bedar",
            &["Sizdah Bedar"],
            persian,
            cultural(CulturalCalendar::Persian, 1, 13),
            "The thirteenth day of the year is spent outdoors.",
        ),
        day(
            "yalda",
            &["Yalda Night"],
            persian,
            cultural(CulturalCalendar::Persian, 9, 30),
            "The longest night of the year, with pomegranates and poetry.",
        ),
        day(
            "enkutatash",
            &["Enkutatash", "Ethiopian New Year"],
            africa,
            cultural(CulturalCalendar::Ethiopian, 1, 1),
            "The Ethiopian New Year.",
        ),
        day(
            "meskel",
            &["Meskel"],
            africa,
            cultural(CulturalCalendar::Ethiopian, 1, 17),
            "The Finding of the True Cross.",
        ),
        day(
            "nayrouz",
            &["Coptic New Year", "Nayrouz"],
            africa,
            cultural(CulturalCalendar::Coptic, 1, 1),
            "The first day of the Coptic year.",
        ),
        day("walpurgis", &["Walpurgis Night"], nordic, on(4, 30), "Bonfires and songs to welcome spring."),
        day(
            "midsummer-eve",
            &["Midsummer Eve"],
            nordic,
            first(Friday, 6, 19),
            "Dancing around the maypole, on the Friday from the 19th to the 25th of June.",
        ),
        day("sankt-hans", &["Sankt Hans Aften", "St. John's Eve"], nordic, on(6, 23), "Bonfires on the beach."),
        day("lucia", &["Saint Lucia's Day", "Lucia"], nordic, on(12, 13), "Processions with candles in the dark."),
        day("new-years-day", &["New Year's Day"], family, on(1, 1), "The first day of the year."),
        day("valentines-day", &["Valentine's Day"], family, on(2, 14), "A day for the ones you love."),
        day("pi-day", &["Pi Day"], family, on(3, 14), "3.14, for everyone who likes numbers or cake."),
        day("april-fools", &["April Fools' Day"], family, on(4, 1), "Do not believe anything today."),
        day("star-wars-day", &["Star Wars Day"], family, on(5, 4), "May the Fourth be with you."),
        day(
            "mothers-day",
            &["Mother's Day"],
            family,
            first(Sunday, 5, 8),
            "The second Sunday of May, as in most countries.",
        ),
        day(
            "mothering-sunday",
            &["Mothering Sunday"],
            family,
            easter(-21),
            "Mother's Day in the United Kingdom and Ireland.",
        ),
        day(
            "mothers-day-norway",
            &["Mother's Day in Norway"],
            family,
            first(Sunday, 2, 8),
            "The second Sunday of February.",
        ),
        day("mothers-day-sweden", &["Mother's Day in Sweden"], family, last(Sunday, 5, 31), "The last Sunday of May."),
        day(
            "fathers-day",
            &["Father's Day"],
            family,
            first(Sunday, 6, 15),
            "The third Sunday of June, as in most countries.",
        ),
        day(
            "fathers-day-nordic",
            &["Father's Day in the Nordic countries"],
            family,
            first(Sunday, 11, 8),
            "The second Sunday of November, except in Denmark.",
        ),
        day("friendship-day", &["Friendship Day"], family, on(7, 30), "The international day of friendship."),
        day("halloween", &["Halloween"], family, on(10, 31), "Pumpkins, costumes and sweets."),
        day(
            "thanksgiving",
            &["Thanksgiving"],
            family,
            first(Thursday, 11, 22),
            "The fourth Thursday of November in the United States.",
        ),
        day("black-friday", &["Black Friday"], family, plus(1, first(Thursday, 11, 22)), "The day after Thanksgiving."),
        day("new-years-eve", &["New Year's Eve"], family, on(12, 31), "The last evening of the year."),
        day("leap-day", &["Leap Day"], family, on(2, 29), "Only exists in leap years."),
    ]
});
