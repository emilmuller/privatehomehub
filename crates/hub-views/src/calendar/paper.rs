//! The calendar on paper, such as the month for the door of the fridge.

use hub_protocol::calendar::{Look, Occurrence};
use hub_words::Region;
use jiff::{ToSpan, civil::Date, tz::TimeZone};

use super::{days, is_bar, page::View};
use crate::paper::{Sheet, escaped, put};

/// What somebody sees of the calendar.
pub struct Shown<'a> {
    pub view: View,
    pub day: Date,
    pub zone: &'a TimeZone,
    pub region: &'a Region,
    pub events: &'a [Entry],
}

/// One thing on the page.
pub struct Entry {
    pub what: Occurrence,
    /// The color of its calendar, such as `#0a84ff`.
    pub color: String,
    /// The first names of who does it, if it is something to do.
    pub doers: Vec<String>,
}

impl Shown<'_> {
    pub fn sheet(&self) -> Sheet {
        let (heading, rest) = self.view.heading(self.day, self.region.first_weekday);
        let title = format!("{heading} {}", rest.trim());
        match self.view {
            View::Month | View::Week => Sheet::new(title.trim(), self.table()).turned(),
            View::Day | View::Agenda | View::Family => Sheet::new(title.trim(), self.list()),
        }
    }

    /// What is on that day: first what lasts all of it, and then by the clock.
    fn on(&self, day: Date) -> Vec<&Entry> {
        let is_on = |one: &&Entry| {
            let (first, last) = days(&one.what, self.zone);
            one.what.look.is_happening() && first <= day && day <= last
        };
        let mut found: Vec<_> = self.events.iter().filter(is_on).collect();
        found.sort_by_key(|one| (!is_bar(&one.what), one.what.starts_at));
        found
    }

    /// When it begins on that day, unless it goes on all of it.
    fn time(&self, one: &Occurrence, day: Date) -> Option<String> {
        let start = self.zone.to_datetime(one.starts_at);
        (!is_bar(one) && start.date() == day).then(|| self.region.time(start.time()))
    }

    fn table(&self) -> String {
        let (from, to) = self.view.range(self.day, self.region.first_weekday);
        let is_month = self.view == View::Month;
        let weeks = from.duration_until(to).as_hours() / (7 * 24);
        let mut out = String::from("<table class=\"days\"><tr>");
        for day in from.series(1.day()).take(7) {
            put(&mut out, "th", "", &day.strftime("%A").to_string());
        }
        out += "</tr>";
        for (at, day) in from.series(1.day()).take_while(|day| *day < to).enumerate() {
            if at % 7 == 0 {
                // As high as the others, unless there is more in it.
                out += &format!("<tr style=\"height:{}%\">", 96 / weeks);
            }
            let is_out = is_month && day.month() != self.day.month();
            out += if is_out { "<td class=\"out\">" } else { "<td>" };
            put(&mut out, "div", "number", &day.day().to_string());
            for one in self.on(day) {
                out += &begin(one);
                if let Some(time) = self.time(&one.what, day) {
                    put(&mut out, "span", "time", &time);
                    out.push(' ');
                }
                out += &named(one);
                out += "</div>";
            }
            out += "</td>";
            if at % 7 == 6 {
                out += "</tr>";
            }
        }
        out + "</table>"
    }

    fn list(&self) -> String {
        let (from, to) = self.view.range(self.day, self.region.first_weekday);
        let mut out = String::from("<div class=\"list\">");
        for day in from.series(1.day()).take_while(|day| *day < to) {
            let found = self.on(day);
            if found.is_empty() {
                continue;
            }
            if self.view == View::Agenda {
                put(&mut out, "h2", "", &day.strftime("%A %-d %B").to_string());
            }
            for one in found {
                out += &begin(one);
                let what = &one.what;
                let end = self.zone.to_datetime(what.ends_at);
                let time = match self.time(what, day) {
                    Some(start) if what.ends_at > what.starts_at => {
                        format!("{start} to {}", self.region.time(end.time()))
                    }
                    Some(start) => start,
                    None if !what.look.is_event() => "Task".into(),
                    None => "All day".into(),
                };
                put(&mut out, "span", "time", &time);
                out += &format!("<div>{}", named(one));
                if !what.location.is_empty() {
                    put(&mut out, "div", "place", &what.location);
                }
                out += "</div></div>";
            }
        }
        out + "</div>"
    }
}

fn begin(one: &Entry) -> String {
    format!("<div class=\"one\" style=\"border-color:{}\">", escaped(&one.color))
}

/// What it is called. Something to do has a box to tick, also with a pen, and says who does it.
fn named(one: &Entry) -> String {
    let title = escaped(&one.what.title);
    let Look::Task { done } = one.what.look else {
        let icon = one.what.icon.as_deref().map(|icon| format!("{} ", escaped(icon)));
        return icon.unwrap_or_default() + &title;
    };
    let mut out = String::new();
    put(&mut out, "i", if done { "box done" } else { "box" }, "");
    out += &if done { format!("<s>{title}</s>") } else { title };
    if !one.doers.is_empty() {
        out.push(' ');
        put(&mut out, "span", "who", &one.doers.join(", "));
    }
    out
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;
    use crate::calendar::ahead::tests::event;

    #[test]
    fn a_month_has_every_day_with_what_is_on() {
        let zone = TimeZone::get("Europe/Oslo").unwrap();
        let called = |title: &str, from, to| Entry {
            what: Occurrence { title: title.into(), ..event(from, to) },
            color: "#0a84ff".into(),
            doers: Vec::new(),
        };
        let mut bins = called("Take out the bins", "2027-01-13T08:30Z", "2027-01-13T09:00Z");
        bins.what.look = Look::Task { done: false };
        bins.doers = vec!["Emma".into()];
        let events = [
            called("Judo", "2027-01-12T16:00Z", "2027-01-12T17:00Z"),
            called("Tea & <cake>", "2027-01-12T08:30Z", "2027-01-12T09:00Z"),
            bins,
        ];
        let region = Region::from_locale("nb-NO");
        let mut shown =
            Shown { view: View::Month, day: date(2027, 1, 5), zone: &zone, region: &region, events: &events };
        let page = shown.sheet().page();
        assert!(page.contains("<h1>January 2027</h1>"), "{page}");
        assert_eq!(page.matches("<td").count(), 35, "{page}");
        assert_eq!(page.matches("height:19%").count(), 5, "{page}");
        let bins = "<i class=\"box\"></i>Take out the bins <span class=\"who\">Emma</span>";
        assert!(page.contains(bins), "{page}");
        assert_eq!(page.matches("class=\"out\"").count(), 4, "{page}");
        let (tea, judo) = (page.find("Tea &amp; &lt;cake&gt;").unwrap(), page.find("Judo").unwrap());
        assert!(tea < judo && page.contains("<span class=\"time\">17:00</span> Judo"), "{page}");

        shown.view = View::Agenda;
        let page = shown.sheet().page();
        assert!(page.contains(">Tuesday 12 January</h2>") && page.contains(">17:00 to 18:00</span>"), "{page}");
        assert_eq!(page.matches("<h2").count(), 2, "{page}");
    }
}
