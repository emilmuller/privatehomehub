//! Data of Stata, from version 1 to the newest. The description of every column is at the beginning, and what the numbers
//! in them stand for is at the end.

use std::{
    collections::HashMap,
    io::{BufReader, Read, Seek, SeekFrom},
};

use dta::stata::dta::{dta_reader::DtaReader, record_reader::RecordReader, value::Value, variable_type::VariableType};

use super::{
    Column, Count, Glance, Source, Table,
    spss::meaning,
    table::{ENOUGH, FIRST, LAST},
};

/// Lists of what numbers stand for. Some surveys have thousands.
const MOST_LISTS: usize = 3_000;

pub fn open(source: &mut dyn Source) -> Option<Glance> {
    source.seek(SeekFrom::Start(0)).ok()?;
    let file = DtaReader::new().from_reader(BufReader::with_capacity(64 << 10, source));
    let mut records = file.read_header().ok()?.read_schema().ok()?.seek_records().ok()?;
    let (header, schema) = (records.header().clone(), records.schema().clone());
    let variables = schema.variables();
    let count = header.observation_count();

    let first = rows(&mut records, ENOUGH.min(FIRST));
    let last = match count {
        0..=5 => Vec::new(),
        count => match records.seek_to_record(count.saturating_sub(LAST as u64).max(FIRST as u64)) {
            Ok(()) => rows(&mut records, LAST),
            Err(_) => Vec::new(),
        },
    };
    let mut lists: HashMap<String, String> = HashMap::new();
    if let Ok(mut reader) = records.seek_value_labels() {
        while lists.len() < MOST_LISTS
            && let Ok(Some(list)) = reader.read_value_label_set()
        {
            let entries = list.entries().iter().map(|one| (one.value().to_string(), one.label().to_owned()));
            lists.insert(list.name().to_owned(), meaning(entries));
        }
    }
    let columns = variables.iter().map(|variable| {
        let kind = match variable.variable_type() {
            VariableType::FixedString(_) | VariableType::LongString => "text",
            // Stata keeps days as numbers as well.
            _ if variable.format().trim_start_matches(['%', '-']).starts_with('t') => "date",
            _ => "number",
        };
        let holds = match lists.get(variable.value_label_name()) {
            Some(list) if !list.is_empty() => format!("{kind}, {list}"),
            _ => kind.into(),
        };
        Column { name: variable.name().into(), holds, about: variable.label().trim().into() }
    });
    let table = Table { count: Count::Exactly(count), columns: columns.collect(), first, last, ..Table::default() };
    let mut facts = Vec::new();
    if !header.dataset_label().trim().is_empty() {
        facts.push(("Title", header.dataset_label().trim().to_owned()));
    }
    facts.extend(header.timestamp().map(|time| ("Last saved", time.to_string())));
    Some(Glance { kind: "Stata data".into(), facts, tables: vec![table], ..Glance::default() })
}

fn rows<R: Read + Seek>(records: &mut RecordReader<R>, most: usize) -> Vec<Vec<String>> {
    let formats: Vec<String> = records.schema().variables().iter().map(|one| one.format().to_owned()).collect();
    let mut rows = Vec::new();
    while rows.len() < most
        && let Ok(Some(record)) = records.read_record()
    {
        rows.push(record.values().iter().zip(&formats).map(|(value, format)| cell(value, format)).collect());
    }
    rows
}

fn cell(value: &Value<'_>, format: &str) -> String {
    let number = match value {
        Value::Byte(number) => number.present().map(f64::from),
        Value::Int(number) => number.present().map(f64::from),
        Value::Long(number) => number.present().map(f64::from),
        // More digits than it had would only be noise.
        Value::Float(number) => number.present().and_then(|number| number.to_string().parse().ok()),
        Value::Double(number) => number.present(),
        Value::String(text) => return text.trim().into(),
        // It is somewhere else in the file.
        Value::LongStringRef(_) => return "…".into(),
    };
    let Some(number) = number else { return String::new() };
    match day(number, format.trim_start_matches(['%', '-'])) {
        Some(day) => day,
        None => number.to_string(),
    }
}

/// Days are counted from 1960, in days, milliseconds or months.
fn day(number: f64, format: &str) -> Option<String> {
    let unit = format.strip_prefix('t')?.chars().next()?;
    let days = match unit {
        'd' => number,
        'c' | 'C' => (number / 86_400_000.).floor(),
        'm' => {
            return Some(format!("{}-{:02}", 1960 + (number / 12.).floor() as i64, number.rem_euclid(12.) as i64 + 1));
        }
        'q' => return Some(format!("{} Q{}", 1960 + (number / 4.).floor() as i64, number.rem_euclid(4.) as i64 + 1)),
        'y' => return Some(number.to_string()),
        _ => return None,
    };
    super::date_after(1960, days as i64)
}
