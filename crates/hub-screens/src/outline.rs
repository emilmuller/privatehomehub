//! What a screen looks like, in words. The AI cannot see what it made, so it reads this.

use hub_protocol::{
    design::{Node, Order, Shape},
    screens::{Button, Form, Item, Look, Part, Series},
};

const MOST_ITEMS: usize = 8;
const MOST_VALUES: usize = 31;

pub fn outline(look: &Look) -> String {
    let mut text = String::new();
    parts(&look.parts, 0, &mut text);
    if let Some(say) = &look.say {
        text.push_str(&format!("[says for a moment: {say}]\n"));
    }
    if text.is_empty() { "(nothing)\n".into() } else { text }
}

fn line(text: &str, depth: usize, into: &mut String) {
    into.push_str(&"  ".repeat(depth));
    into.push_str(text);
    into.push('\n');
}

fn parts(all: &[Part], depth: usize, into: &mut String) {
    for part in all {
        one(part, depth, into);
    }
}

fn one(part: &Part, depth: usize, into: &mut String) {
    let titled = |title: &Option<String>| title.as_ref().map(|title| format!(" “{title}”")).unwrap_or_default();
    match part {
        Part::Text { text, .. } | Part::Markdown { text } => line(text, depth, into),
        Part::Row { parts: inside } => {
            line("side by side:", depth, into);
            parts(inside, depth + 1, into);
        }
        Part::Grid { parts: inside, .. } => {
            line("grid:", depth, into);
            parts(inside, depth + 1, into);
        }
        Part::Card { title, parts: inside, .. } => {
            line(&format!("card{}:", titled(title)), depth, into);
            parts(inside, depth + 1, into);
        }
        Part::List { items, title } => {
            line(&format!("list{}, {} items:", titled(title), items.len()), depth, into);
            list(items, depth + 1, into);
        }
        Part::Board { columns } => {
            for column in columns {
                line(&format!("column “{}”, {} items:", column.title, column.items.len()), depth, into);
                list(&column.items, depth + 1, into);
            }
        }
        Part::Table { columns, rows } => {
            let titles: Vec<_> = columns.iter().map(|column| column.title.as_str()).collect();
            line(&format!("table of {} rows: {}", rows.len(), titles.join(" | ")), depth, into);
            for row in rows.iter().take(MOST_ITEMS) {
                let cells: Vec<_> = row.cells.iter().map(|cell| cell.0.as_str()).collect();
                line(&cells.join(" | "), depth + 1, into);
            }
        }
        Part::Stat { label, value, note, .. } => {
            line(&format!("{label}: {value}{}", titled(note)), depth, into);
        }
        Part::Progress { value, label, end, .. } => {
            let percent = (value * 100.).round();
            line(&format!("progress{}: {percent}%{}", titled(label), titled(end)), depth, into);
        }
        Part::Chart { kind, labels, series, unit } => {
            let unit = unit.as_ref().map(|unit| format!(" in {unit}")).unwrap_or_default();
            line(&format!("{} chart{unit}:", format!("{kind:?}").to_lowercase()), depth, into);
            for one in series {
                line(&values(one, labels.iter().map(|label| label.0.as_str())), depth + 1, into);
            }
        }
        Part::Button(button) => line(&pressable(button), depth, into),
        Part::Form(form) => line(&fields(form), depth, into),
        Part::Tabs { options, value, .. } => {
            let shown = |choice: &hub_protocol::screens::Choice| {
                if choice.value == *value { format!("*{}*", choice.label) } else { choice.label.clone() }
            };
            line(&format!("tabs: {}", options.iter().map(shown).collect::<Vec<_>>().join(" | ")), depth, into);
        }
        Part::Slider { name, label, value, least, most, unit, .. } => {
            let (label, unit) = (label.as_ref().unwrap_or(name), unit.as_deref().unwrap_or_default());
            line(&format!("slider “{label}”: {value} {unit}, from {least} to {most}"), depth, into);
        }
        Part::Search { value, .. } => line(&format!("search field “{value}”"), depth, into),
        Part::Empty { title, text, button, .. } => {
            let button = button.as_ref().map(pressable).unwrap_or_default();
            line(&format!("nothing here: {title}{} {button}", titled(text)), depth, into);
        }
        Part::Divider => line("---", depth, into),
        Part::Event { id, day } => {
            let day = day.map(|day| format!(" on {day}")).unwrap_or_default();
            line(&format!("the event {id}{day}"), depth, into);
        }
        Part::Agenda { from, until, text, .. } => {
            let until = until.filter(|until| until != from).map(|until| format!(" to {until}")).unwrap_or_default();
            line(&format!("the calendar for {from}{until}{}", titled(text)), depth, into);
        }
        Part::Photos { ids, search, title } => line(&things("photos", ids.len(), search, title), depth, into),
        Part::Files { ids, search, title } => line(&things("files", ids.len(), search, title), depth, into),
        Part::Attachments { id, title } => line(&format!("attached to {id}{}", titled(title)), depth, into),
        Part::Devices { ids, room, floor, kind, title } => {
            let kind = kind.map(|kind| format!("{kind:?}").to_lowercase());
            let which = [room, floor, &kind].into_iter().flatten().cloned().collect::<Vec<_>>().join(", ");
            line(&things("devices", ids.len(), &Some(which).filter(|which| !which.is_empty()), title), depth, into);
        }
        Part::Automation { id, .. } => line(&format!("the automation {id}"), depth, into),
        Part::Drawing { about, .. } => line(&format!("drawing: {about}"), depth, into),
        Part::Design(node) => design(node, depth, into),
        Part::OnDevice(program) => {
            line(&format!("a program that runs on the device: {}", program.about), depth, into);
        }
        Part::Unknown => line("(unknown)", depth, into),
    }
}

/// The words of a design in the order in which people read them.
fn design(node: &Node, depth: usize, into: &mut String) {
    if let Some(words) = in_one_line(node) {
        if !words.trim().is_empty() {
            line(words.trim(), depth, into);
        }
        return;
    }
    if let Some(part) = &node.part {
        one(part, depth, into);
    }
    if node.press.is_some() {
        let about = node.about.as_ref().map(|about| format!(" “{about}”")).unwrap_or_default();
        line(&format!("(press{about}):"), depth, into);
    }
    let depth = if node.press.is_some() { depth + 1 } else { depth };
    node.inside.iter().for_each(|node| design(node, depth, into));
}

/// The words of something that stands in one line. None if there are several.
fn in_one_line(node: &Node) -> Option<String> {
    let words = if !node.words.is_empty() {
        node.words.iter().map(|span| span.text.as_str()).collect::<String>().replace('\n', " / ")
    } else if let Some(drawing) = &node.drawing {
        let mut texts = Vec::new();
        drawing.shapes.iter().for_each(|shape| texts_of(shape, &mut texts));
        let texts = texts.join(", ");
        match (&node.about, texts.is_empty()) {
            (Some(about), true) => format!("[drawing: {about}]"),
            (Some(about), false) => format!("[drawing: {about}: {texts}]"),
            (None, true) => String::new(),
            (None, false) => format!("[drawing: {texts}]"),
        }
    } else if node.photo.is_some() {
        format!("[photo{}]", node.about.as_ref().map(|about| format!(": {about}")).unwrap_or_default())
    } else if node.part.is_some() {
        return None;
    } else {
        let inside: Vec<_> = node.inside.iter().map(in_one_line).collect::<Option<_>>()?;
        let inside: Vec<_> = inside.into_iter().filter(|words| !words.trim().is_empty()).collect();
        if inside.len() > 1 && !matches!(node.place.order, Order::Right | Order::Left) {
            return None;
        }
        inside.join("  ")
    };
    let words = match (&node.about, words.trim().is_empty()) {
        (Some(about), true) => about.clone(),
        _ => words,
    };
    Some(if node.press.is_some() { format!("({words})") } else { words })
}

fn texts_of(shape: &Shape, into: &mut Vec<String>) {
    if !shape.text.trim().is_empty() {
        into.push(shape.text.trim().to_owned());
    }
    shape.inside.iter().for_each(|shape| texts_of(shape, into));
}

fn list(items: &[Item], depth: usize, into: &mut String) {
    for item in items.iter().take(MOST_ITEMS) {
        let mut words = match item.checked {
            Some(true) => "[x] ".to_owned(),
            Some(false) => "[ ] ".into(),
            None => String::new(),
        };
        words.push_str(&item.title);
        for more in [&item.text, &item.person, &item.end].into_iter().flatten() {
            words.push_str(&format!(" · {more}"));
        }
        for tag in &item.tags {
            words.push_str(&format!(" #{}", tag.text));
        }
        for button in &item.buttons {
            words.push_str(&format!(" {}", pressable(button)));
        }
        line(&words, depth, into);
    }
    if items.len() > MOST_ITEMS {
        line(&format!("… {} more", items.len() - MOST_ITEMS), depth, into);
    }
}

/// Such as `Spent: Jan 120, Feb 80`.
fn values<'a>(series: &Series, labels: impl Iterator<Item = &'a str>) -> String {
    let all = labels.zip(&series.values).map(|(label, value)| match value {
        Some(value) => format!("{label} {value}"),
        None => format!("{label} –"),
    });
    let mut shown: Vec<_> = all.take(MOST_VALUES).collect();
    if series.values.len() > MOST_VALUES {
        shown.push(format!("… {} more", series.values.len() - MOST_VALUES));
    }
    let name = if series.name.is_empty() { String::new() } else { format!("{}: ", series.name) };
    format!("{name}{}", shown.join(", "))
}

fn things(what: &str, count: usize, search: &Option<String>, title: &Option<String>) -> String {
    let title = title.as_ref().map(|title| format!(" “{title}”")).unwrap_or_default();
    match search {
        Some(words) => format!("{what}{title} found for “{words}”"),
        None => format!("{count} {what}{title}"),
    }
}

fn pressable(button: &Button) -> String {
    format!("({})", button.label)
}

fn fields(form: &Form) -> String {
    let name = |field: &hub_protocol::screens::Field| match (field.label.as_str(), &field.placeholder) {
        ("", Some(text)) => format!("[{text}]"),
        ("", None) => format!("[{}]", field.name),
        (label, _) => format!("[{label}]"),
    };
    let button = form.button.as_deref().unwrap_or("Add");
    format!("form: {} ({button})", form.fields.iter().map(name).collect::<Vec<_>>().join(" "))
}
