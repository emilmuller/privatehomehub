//! What some of the ready-made parts look like, written the way the AI writes its designs. Those that people press or slide
//! are often a piece of a design, so a picture with a box in their place would say little about how it looks.

use hub_design::{Reader, is_icon, number};
use hub_protocol::{
    design::Node,
    screens::{Button, Part},
};
use jiff::tz::TimeZone;
use serde_json::{Value, json};

use crate::chart;

/// None for those that are shown as a box with words in it.
pub fn drawn(part: &Part, dark: bool, on_card: bool) -> Option<Node> {
    let html = match part {
        Part::Text { text, .. } => element("div", "", vec![text.clone().into()]),
        Part::Divider => element("hr", "", vec![]),
        Part::Button(one) => element("div", "flex", vec![button(one)]),
        Part::Tabs { options, value, .. } => {
            let one = |choice: &hub_protocol::screens::Choice| {
                let look = match choice.value == *value {
                    true if dark => "bg-track",
                    true => "bg-white shadow-sm",
                    false => "text-quiet",
                };
                let look = format!("flex shrink-0 items-center rounded-sm px-2.5 font-medium {look}");
                element("div", &look, vec![choice.label.clone().into()])
            };
            let tabs = element("div", "flex h-8 rounded-md bg-subtle p-0.5", options.iter().map(one).collect());
            element("div", "flex", vec![tabs])
        }
        Part::Progress { value, label, end, .. } => {
            let ends = [("font-medium", label), ("text-quiet", end)]
                .map(|(look, words)| element("div", look, vec![words.clone().unwrap_or_default().into()]));
            let ends =
                (label.is_some() || end.is_some()).then(|| element("div", "flex justify-between gap-3", ends.into()));
            let bar = filled("h-2.5", *value, vec![]);
            element("div", "flex w-full flex-col gap-2.5", ends.into_iter().chain([bar]).collect())
        }
        Part::Slider { name, label, value, least, most, unit, .. } => {
            let words = [
                element("div", "min-w-0 truncate text-quiet", vec![label.as_ref().unwrap_or(name).clone().into()]),
                element("div", "shrink-0", vec![number(*value, unit.as_deref()).into()]),
            ];
            let share = if most > least { ((value - least) / (most - least)) as f32 } else { 0. };
            let knob = element("div", "size-[22px] shrink-0 rounded-full bg-white shadow-sm", vec![]);
            let line = filled("h-[30px]", share, vec![knob]);
            let words = element("div", "flex justify-between gap-3 text-[13px]", words.into());
            element("div", "flex w-full flex-col gap-1.5", vec![words, line])
        }
        Part::Chart { kind, labels, series, unit } => chart::html(*kind, labels, series, unit.as_deref()),
        _ => return None,
    };
    let is_large = matches!(part, Part::Chart { .. } | Part::Slider { .. });
    let html = if is_large && !on_card { element("div", "rounded-2xl bg-card p-5", vec![html]) } else { html };
    Reader::new(&TimeZone::UTC).read(&[html]).ok()
}

pub fn element(tag: &str, class: &str, inside: Vec<Value>) -> Value {
    json!({ "tag": tag, "attrs": { "class": class }, "inside": inside })
}

fn button(Button { label, icon, primary, danger, .. }: &Button) -> Value {
    let look = match (primary, danger) {
        (_, true) => "border border-line text-critical",
        (true, _) => "bg-accent text-on-accent",
        _ => "border border-line bg-subtle",
    };
    let icon = icon.as_ref().filter(|name| is_icon(name));
    let icon = icon.map(|name| json!({ "tag": "icon", "attrs": { "name": name, "class": "size-4" }, "inside": [] }));
    let inside = icon.into_iter().chain([label.clone().into()]).collect();
    element("div", &format!("flex h-8 shrink-0 items-center gap-[7px] whitespace-nowrap rounded px-3 {look}"), inside)
}

/// A line that is filled up to here, with something at that end of it.
fn filled(high: &str, share: f32, end: Vec<Value>) -> Value {
    let mut fill = element("div", "flex h-full min-w-[30px] items-center justify-end rounded-full bg-accent p-1", end);
    fill["attrs"]["style"] = format!("width: {}%", share.clamp(0., 1.) * 100.).into();
    element("div", &format!("w-full overflow-hidden rounded-full bg-track {high}"), vec![fill])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_in_them_can_be_drawn() {
        let parts = json!([
            { "part": "text", "text": "Hi" },
            { "part": "divider" },
            { "part": "button", "label": "Start", "icon": "play", "primary": true, "press": { "ask": "Start" } },
            { "part": "tabs", "name": "look", "value": "a", "options": [{ "label": "A", "value": "a" }] },
            { "part": "progress", "value": 0.4, "label": "Read", "end": "4 of 10" },
            { "part": "chart", "kind": "bar", "labels": ["A", "B"], "series": [{ "values": [1, null] }] },
            { "part": "chart", "kind": "donut", "labels": ["A", "B"], "series": [{ "values": [1, 3] }] },
            { "part": "slider", "name": "years", "value": 25, "least": 5, "most": 30, "unit": "years" },
        ]);
        for part in parts.as_array().unwrap() {
            let part: Part = serde_json::from_value(part.clone()).unwrap();
            assert!(drawn(&part, true, false).is_some(), "{part:?}");
        }
        assert!(drawn(&Part::Markdown { text: "Hi".into() }, true, false).is_none());
    }
}
