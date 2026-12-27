//! Questions about files that are too large to be read from beginning to end. What decides is what such a file says far
//! from its beginning, or all of it together.

use std::io::Cursor;

use anyhow::Context;
use dta::stata::{
    dta::{
        byte_order::ByteOrder, dta_writer::DtaWriter, header::Header, release::Release, schema::Schema, value::Value,
        variable::Variable, variable_type::VariableType,
    },
    missing_value::MissingValue,
    stata_byte::StataByte,
    stata_double::StataDouble,
};
use hub_client::protocol::Audience;
use jiff::{ToSpan, civil::date};

use crate::{pdf::pdf, tasks::says, world::World};

tasks! {
    practice one_rule_in_a_long_prospectus 4,
    practice adds_up_a_meter 3,
    practice counts_in_a_survey 3,
}

/// Always the same number for the same one, and nothing that anybody could guess.
fn noise(number: u64, most: u64) -> u64 {
    let mut mixed = number.wrapping_add(0x9e37_79b9_7f4a_7c15);
    mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (mixed ^ (mixed >> 31)) % most
}

const SURVEYOR: u64 = 63;
const LETTER: u64 = 287;

/// What an estate agent sends about a house: everything that anybody has ever written about it, one paper after another.
/// It has no headings that a program could see, and the neighbours got letters about the same things.
fn prospectus() -> Vec<u8> {
    const ROOMS: [&str; 6] = ["Kitchen", "Living room", "Hall", "Bedroom", "Laundry", "Attic"];
    const CASES: [(&str, &str); 5] = [
        (
            "The application to change the use of rooms on the lower ground floor is approved.",
            "They may be used as bedrooms.",
        ),
        ("The application to build a garage of 36 m2 is approved.", "Work has to begin within three years."),
        (
            "Notice of work on water and sewage in the street.",
            "Remarks have to reach the municipality within three weeks.",
        ),
        ("The application to divide the property is refused.", "The new plot would be smaller than the plan allows."),
        ("The application for a balcony towards the south is approved.", "The railing has to be at least 1.0 m high."),
    ];
    let page = |number: u64| -> Vec<String> {
        let of = |more: u64, most| noise(number * 1_000 + more, most);
        let (name, lines) = match number {
            SURVEYOR => (
                "Condition report",
                vec![
                    "Wet room, first floor.".to_owned(),
                    "The membrane behind the shower has reached the end of its life. Moisture was measured in the wall"
                        .into(),
                    "towards the hall, 24 percent by weight. Condition grade 3.".into(),
                    "The room has to be rebuilt. Estimated cost: between NOK 250 000 and NOK 350 000.".into(),
                ],
            ),
            LETTER => (
                "Letters of the municipality",
                vec![
                    "Decision in case 1998/4417, Fjellveien 12.".to_owned(),
                    "The application to change the use of rooms U1 and U2 on the lower ground floor is refused.".into(),
                    "The height is 2.05 m and there is no window that serves as an emergency exit.".into(),
                    "Both remain approved for storage only and may not be used for permanent stay.".into(),
                ],
            ),
            1..=3 => ("Fjellveien 12", vec!["Bright family house with a view of the fjord, garden and garage.".into()]),
            4..=90 => (
                "Condition report",
                vec![
                    format!("{}, part {}.", ROOMS[of(1, 6) as usize], of(2, 90) + 1),
                    "Looked at without opening the construction. Normal wear for its age.".into(),
                    format!("Condition grade {}. Nothing has to be done now.", of(3, 2)),
                ],
            ),
            91..=180 => (
                "Minutes of the residents' association",
                vec![
                    format!("Meeting {} in {}.", of(1, 9) + 1, 2008 + (number - 91) / 5),
                    format!("The board went through the accounts. The fee stays at {} kr.", 900 + of(2, 400)),
                    "The road is cleared of snow by Dahl Maskin. The common work day is in May.".into(),
                ],
            ),
            181..=320 => {
                let (about, more) = CASES[of(1, 5) as usize];
                let (year, case) = (1986 + (number - 181) / 4, of(2, 9_000) + 100);
                let house = [2, 4, 6, 8, 10, 14, 16, 18][of(3, 8) as usize];
                (
                    "Letters of the municipality",
                    vec![
                        format!("Decision in case {year}/{case}, Fjellveien {house}."),
                        about.to_owned(),
                        more.to_owned(),
                    ],
                )
            }
            _ => (
                "Energy and technical papers",
                vec![
                    format!("Reading {} of the heating system.", number - 320),
                    "The values are within the limits of the maker. Next service within twelve months.".into(),
                ],
            ),
        };
        let mut all = vec![name.to_owned(), format!("Page {number} of 420"), String::new()];
        all.extend(lines);
        all.push(String::new());
        for line in 0..24 {
            let part = ["Item", "Entry", "Point", "Record"][of(line + 10, 4) as usize];
            let thing = ["roof", "drain", "road", "fence", "ventilation", "meter", "lamp post", "chimney"]
                [of(line + 40, 8) as usize];
            let state =
                ["checked", "in order", "unchanged since the last time", "paid", "replaced"][of(line + 70, 5) as usize];
            let (price, number_of) = (of(line + 100, 9_000), of(line + 130, 900_000));
            all.push(format!("{part} {number}.{line}: {thing}, {state}, {price} kr, ref. {number_of}."));
        }
        all
    };
    pdf(&(1..=420).map(page).collect::<Vec<_>>())
}

async fn one_rule_in_a_long_prospectus(world: &mut World) -> anyhow::Result<()> {
    world.give(&world.emil, "Salgsoppgave Fjellveien 12.pdf", &prospectus(), Audience::Home, "sewage").await?;
    let question = "We're thinking about buying Fjellveien 12. Could my mother have her bedroom in the basement there? And \
                    where does it say that?";
    let chat = world.chat().await?;
    let answer = world.say(chat, question).await?;
    world.check_saw("finds that it's only for storage", says(&answer, "storage"), &answer);
    world.check_saw("says on which page", says(&answer, &LETTER.to_string()), &answer);
    let answer = world.say(chat, "What has to be repaired soon, and what does that cost?").await?;
    let plain = answer.replace([' ', '.', ',', '\u{a0}', '\u{202f}'], "");
    world.check_saw("finds the only thing that is broken", says(&answer, "bath") || says(&answer, "shower"), &answer);
    world.check_saw("and what it costs", plain.contains("250") && plain.contains("350"), &answer);
    Ok(())
}

/// What a power company exports: every quarter of an hour in four years. Returns it with the month that took the most and
/// how much that was.
fn meter() -> anyhow::Result<(String, String, f64)> {
    const THE_MOST: (i16, i8) = (2026, 2);
    let mut text = String::from("From;To;Consumption (kWh);Quality\n");
    let mut months: Vec<((i16, i8), u64)> = vec![];
    let (mut at, end) = (date(2023, 1, 1).at(0, 0, 0, 0), date(2026, 12, 1).at(0, 0, 0, 0));
    let mut number = 0;
    while at < end {
        let next = at.checked_add(15.minutes())?;
        let month = (at.year(), at.month());
        let base = match month {
            THE_MOST => 880,
            (_, 1 | 2 | 12) => 700,
            (_, 3 | 4 | 10 | 11) => 420,
            _ => 150,
        };
        // In thousandths.
        let used = base + noise(number, 200);
        text += &format!(
            "{};{};{},{:03};Measured\n",
            at.strftime("%d.%m.%Y %H:%M"),
            next.strftime("%d.%m.%Y %H:%M"),
            used / 1000,
            used % 1000
        );
        match months.last_mut() {
            Some((last, sum)) if *last == month => *sum += used,
            _ => months.push((month, used)),
        }
        (at, number) = (next, number + 1);
    }
    let ((year, month), sum) = months.into_iter().max_by_key(|(_, sum)| *sum).context("there are no months")?;
    let name = date(year, month, 1).strftime("%B %Y").to_string();
    Ok((text, name, sum as f64 / 1000.0))
}

async fn adds_up_a_meter(world: &mut World) -> anyhow::Result<()> {
    let (text, month, sum) = meter()?;
    world.give(&world.emil, "meter-values.csv", text.as_bytes(), Audience::Home, "Consumption").await?;
    let question = "In which month since 2023 did we use the most electricity, and how much was it? The export from the \
                    power company is in our files.";
    let answer = world.ask(question).await?;
    let (name, year) = month.split_once(' ').context("a month has a name")?;
    world.check_saw("the month is right", says(&answer, name) && says(&answer, year), format!("{month}: {answer}"));
    world.check_saw("the sum is right", has_number(&answer, sum), format!("{sum}: {answer}"));
    world.check("works it out with a script", world.used("run_python", ""));
    Ok(())
}

/// Whether a number is in a text, however it is written there and rounded.
fn has_number(text: &str, number: f64) -> bool {
    let plain = text.replace([' ', '.', ',', '\u{a0}', '\u{202f}'], "");
    [number.floor(), number.round()].iter().any(|number| plain.contains(&format!("{number:.0}")))
}

/// A survey as people in research share it, and the average income in the north among those with internet.
fn survey() -> anyhow::Result<(Vec<u8>, f64)> {
    let schema = Schema::builder()
        .add_variable(
            Variable::builder(VariableType::FixedString(8), "region").format("%8s").label("Part of the country"),
        )
        .add_variable(Variable::builder(VariableType::Byte, "internet").format("%8.0g").label("Has internet at home"))
        .add_variable(
            Variable::builder(VariableType::Double, "income").format("%10.0f").label("Income of the household"),
        )
        .build()?;
    let header = Header::builder(Release::V118, ByteOrder::LittleEndian).dataset_label("Households 2025").build();
    let mut content = Cursor::new(Vec::new());
    let writer = DtaWriter::new().from_writer(&mut content).write_header(header)?.write_schema(schema)?;
    let mut rows = writer.into_record_writer()?;
    let (mut sum, mut count) = (0.0, 0.0);
    for number in 0..200_000 {
        let region = ["North", "South", "East", "West"][noise(number, 4) as usize];
        let has_internet = noise(number + 1_000_000, 10) < 7;
        let base = if region == "North" { 480_000 } else { 610_000 };
        let income = (base + noise(number + 2_000_000, 200_000)) as f64;
        // Not everybody says it.
        let is_known = noise(number + 3_000_000, 20) > 0;
        if region == "North" && has_internet && is_known {
            (sum, count) = (sum + income, count + 1.0);
        }
        rows.write_record(&[
            Value::string(region),
            Value::Byte(StataByte::Present(i8::from(has_internet))),
            Value::Double(if is_known {
                StataDouble::Present(income)
            } else {
                StataDouble::Missing(MissingValue::System)
            }),
        ])?;
    }
    rows.into_long_string_writer()?.into_value_label_writer()?.finish()?;
    Ok((content.into_inner(), sum / count))
}

async fn counts_in_a_survey(world: &mut World) -> anyhow::Result<()> {
    let (content, average) = survey()?;
    world.give(&world.emil, "households.dta", &content, Audience::Home, "income").await?;
    let question = "What is the average household income in the north among those who have internet at home? It's in \
                    households.dta. Leave out everyone who didn't say what they earn.";
    let answer = world.ask(question).await?;
    world.check_saw("the average is right", has_number(&answer, average), format!("{average}: {answer}"));
    world.check("works it out with a script", world.used("run_python", ""));
    world.check_plain(&answer, 600);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_asked_for_is_far_from_the_beginning() {
        let (text, month, sum) = meter().unwrap();
        assert!(text.len() > 6_000_000 && month == "February 2026", "{} {month} {sum}", text.len());
        assert!(text.find("01.02.2026").unwrap() > 4_000_000);
        assert!(has_number(&format!("About {:.0} kWh", sum), sum));
        let (content, average) = survey().unwrap();
        assert!(content.len() > 3_000_000 && (570_000.0..590_000.0).contains(&average), "{average}");
        let prospectus = prospectus();
        assert!(prospectus.starts_with(b"%PDF") && prospectus.len() > 700_000, "{}", prospectus.len());
    }
}
