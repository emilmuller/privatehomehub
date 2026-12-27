//! Who does a task, in the form where somebody adds or changes it: the people, how they share what repeats, and that it goes
//! where they can see it.

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, Context, Entity, SharedString, div, px};
use hub_app::{Account, names};
use hub_client::protocol::screens::{Choice, Turns};
use hub_dates::who::Doer;
use hub_repeat_ui::RepeatChoice;
use hub_ui::{ActiveStyle, Icon, Segmented, Shown, StyledText, flyout, form_block, form_row, form_words, smooth};
use jiff::{ZonedDateTime, civil::Date};

use crate::form::{Entry, FormView};

const WAYS: [Turns; 3] = [Turns::Fair, Turns::Fixed, Turns::Together];

fn is_me(option: &Choice, cx: &App) -> bool {
    cx.try_global::<Account>().is_some_and(|account| account.me.person.id.to_string() == option.value)
}

/// Those whom a text can name, in the order of the options.
pub(crate) fn doers<'a>(options: &'a [Choice], cx: &App) -> Vec<Doer<'a>> {
    options.iter().map(|option| Doer { name: &option.label, is_me: is_me(option, cx) }).collect()
}

/// Such as `You and Alice`.
fn together(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [only] => only.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// Such as `You on Sun 27 Dec, Alice on Sun 3 Jan 2027, then you again`. Without days, nobody knows yet when that will be.
fn one_by_one(names: &[String], days: &[Date], today: Date) -> String {
    let in_text = |name: &String| if name == "You" { "you".to_owned() } else { name.clone() };
    let again = names.first().map(|name| format!("then {} again", in_text(name)));
    let on = |day: &Date| day.strftime(if day.year() == today.year() { "%a %-d %b" } else { "%a %-d %b %Y" });
    let mut words: Vec<String> = match days {
        [] => {
            let one = |(at, name)| if at == 0 { format!("{name} first") } else { format!("then {}", in_text(name)) };
            names.iter().enumerate().map(one).collect()
        }
        days => names.iter().zip(days).map(|(name, day)| format!("{name} on {}", on(day))).collect(),
    };
    match words.len() {
        all if all == names.len() => words.extend(again),
        _ if days.len() > 2 => words.push("and so on".into()),
        // It ends before everyone had a turn.
        _ => {}
    }
    words.join(", ")
}

fn what_it_does(turns: Turns) -> &'static str {
    match turns {
        Turns::Fair => "If someone steps in for another, the turns even out afterwards.",
        Turns::Fixed => "The order stays the same, even if someone steps in for another.",
        Turns::Together => "Everyone does it each time.",
    }
}

impl FormView {
    /// The names of those in the field for people, with the one who fills it in as `You`.
    fn doing(&self, index: usize, cx: &App) -> Vec<String> {
        let Entry::People(picked) = &self.fields[index] else { return vec![] };
        let options = &self.form.fields[index].options;
        let name = |option: &Choice| match is_me(option, cx) {
            true => "You".to_owned(),
            false => option.label.split_whitespace().next().unwrap_or_default().to_owned(),
        };
        picked.iter().filter_map(|at| options.get(*at)).map(name).collect()
    }

    fn people(&self) -> Option<usize> {
        self.fields.iter().position(|entry| matches!(entry, Entry::People(_)))
    }

    fn repeat(&self) -> Option<&Entity<RepeatChoice>> {
        self.fields.iter().find_map(|entry| match entry {
            Entry::Repeat(repeat) => Some(repeat),
            _ => None,
        })
    }

    /// How several people share it, once there are several.
    fn sharing(&self, cx: &App) -> Option<Sharing> {
        let turns = self.fields.iter().position(|entry| matches!(entry, Entry::Turns(_)))?;
        let Entry::Turns(how) = self.fields[turns] else { return None };
        let names = self.doing(self.people()?, cx);
        let days = self.repeat()?.read(cx).coming();
        (names.len() > 1).then(|| Sharing {
            field: turns,
            how,
            words: days.map(|days| how_in_words(&names, how, days)),
        })
    }

    /// Whether the line about who does it when says already on which days.
    pub(crate) fn says_days(&self, cx: &App) -> bool {
        self.sharing(cx).is_some_and(|sharing| sharing.words.is_some() && sharing.how != Turns::Together)
    }

    /// Those who are picked, and in the same line the place to change that.
    pub(crate) fn people_in_a_line(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let names = self.doing(index, cx);
        let words = match names.is_empty() {
            true => self.form.fields[index].placeholder.clone().unwrap_or_else(|| "Assign to".into()),
            false => names.join(", "),
        };
        let this = cx.entity();
        flyout(
            ("people", index),
            Shown::new("people-shown", "Assigned to", words).in_form(),
            Anchor::TopCenter,
            move |_, cx| this.update(cx, |this, cx| this.people_panel(index, cx)),
        )
        .into_any_element()
    }

    fn people_panel(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let sharing = self.sharing(cx).map(|sharing| {
            let ways = sharing.words.is_some().then(|| self.ways(&sharing, cx));
            let words = sharing.sentences().map(|words| div().text_caption(&style).child(words));
            div().flex().flex_col().gap(px(8.)).children(ways).children(words)
        });
        div()
            .flex()
            .flex_col()
            .w(px(340.))
            .gap(px(14.))
            .child(self.chips(index, "Who does it", cx))
            .child(smooth("sharing").children(sharing))
            .into_any_element()
    }

    /// Everyone there is to choose from.
    pub(crate) fn chips(
        &self,
        index: usize,
        label: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> hub_ui::Labeled {
        let Entry::People(picked) = &self.fields[index] else { return names(label, [].into_iter(), |_, _, _| {}, cx) };
        let options = self.form.fields[index].options.iter().enumerate();
        let options = options.map(|(at, one)| (one.value.parse().ok(), one.label.as_str(), picked.contains(&at)));
        let pick = cx.listener(move |this, at: &usize, window, cx| {
            if let Entry::People(picked) = &mut this.fields[index] {
                match picked.iter().position(|known| known == at) {
                    Some(place) => _ = picked.remove(place),
                    None => picked.push(*at),
                }
            }
            this.belong();
            this.changed(window, cx);
            cx.notify();
        });
        names(label, options, move |at, window, cx| pick(&at, window, cx), cx)
    }

    fn ways(&self, sharing: &Sharing, cx: &mut Context<Self>) -> Segmented {
        let field = sharing.field;
        let pick = cx.listener(move |this, picked: &usize, window, cx| {
            this.fields[field] = Entry::Turns(WAYS[*picked]);
            this.changed(window, cx);
            cx.notify();
        });
        let options = ["Take turns", "Fixed order", "Together"].map(Into::into).to_vec();
        let selected = WAYS.iter().position(|way| *way == sharing.how).unwrap_or_default();
        Segmented::of("turns", options, selected, move |index, window, cx| pick(&index, window, cx))
    }

    /// The row for how they share it, below the one for the people.
    pub(crate) fn turns_row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let row = self.sharing(cx).map(|sharing| {
            let label = self.form.fields[index].label.clone();
            let ways = sharing.words.is_some().then(|| form_row(label, self.ways(&sharing, cx), cx));
            let is_alone = ways.is_none();
            let words = sharing.sentences().map(|words| match is_alone {
                true => form_block().child(div().text_caption(&cx.style()).child(words)),
                false => form_words(words, cx),
            });
            div().w_full().children(ways).children(words)
        });
        smooth("turns-row").children(row).into_any_element()
    }

    /// Below the fields of a quick form: who does it when, and where it goes if that is not where it usually would.
    pub(crate) fn doing_in_a_line(&self, cx: &App) -> Vec<AnyElement> {
        let style = cx.style();
        let c = style.colors.accent_text;
        let line = |icon: Icon, words: String| {
            let icon = icon.size(px(14.)).flex_none().text_color(c);
            let words = div().flex_1().min_w_0().child(words);
            let line = div().flex().items_center().gap(px(8.)).px(px(4.)).text_caption(&style);
            line.child(icon).child(words).into_any_element()
        };
        let who = self.sharing(cx).and_then(|sharing| sharing.words);
        let who = who.map(|words| line(Icon::People, words));
        who.into_iter().chain(self.goes(cx).map(|words| line(crate::icon("chores"), words))).collect()
    }

    /// The same for a widget, where all of it is one line.
    pub(crate) fn said_in_a_line(&self, is_narrow: bool, cx: &App) -> Option<AnyElement> {
        let style = cx.style();
        let c = style.colors.accent_text;
        let who = self.people().map(|index| together(&self.doing(index, cx))).filter(|who| !who.is_empty());
        let list = self.moved_from.as_ref().and(self.list()).and_then(|list| match self.fields[list] {
            Entry::Choice(picked) => Some(self.form.fields[list].options.get(picked?)?.label.clone()),
            _ => None,
        });
        let icon = |icon: Icon| icon.size(px(13.)).flex_none().text_color(c);
        let icons = [who.as_ref().map(|_| Icon::People), list.as_ref().map(|_| crate::icon("chores"))];
        let words = [who, list].into_iter().flatten().collect::<Vec<_>>().join(", ");
        if words.is_empty() {
            return None;
        }
        Some(match is_narrow {
            true => {
                div().flex().flex_none().gap(px(4.)).children(icons.into_iter().flatten().map(icon)).into_any_element()
            }
            false => {
                let words = div().text_caption(&style).text_color(c).truncate().child(words);
                div().max_w(gpui_kit::relative(0.45)).flex_none().child(words).into_any_element()
            }
        })
    }

    /// Where it goes, if somebody has not chosen that themselves.
    fn goes(&self, cx: &App) -> Option<String> {
        self.moved_from.as_ref()?;
        let list = self.list()?;
        let Entry::Choice(Some(picked)) = self.fields[list] else { return None };
        let to = self.form.fields[list].options.get(picked)?;
        let people = self.people();
        let others = people.map(|index| {
            let Entry::People(picked) = &self.fields[index] else { return vec![] };
            let sees_there = |at: &&usize| {
                self.form.fields[index]
                    .options
                    .get(**at)
                    .is_some_and(|option| option.at.is_some() && option.at == to.at)
            };
            let names = self.doing(index, cx);
            picked
                .iter()
                .enumerate()
                .filter(|(_, at)| sees_there(at))
                .filter_map(|(nth, _)| names.get(nth).cloned())
                .collect()
        });
        Some(match others.unwrap_or_default().as_slice() {
            [] => format!("Goes on {}.", to.label),
            others => format!("Goes on {}, so that {} can see it.", to.label, together(others)),
        })
    }

    /// The field that says where it goes.
    pub(crate) fn list(&self) -> Option<usize> {
        let mut all = self.form.fields.iter().zip(&self.fields);
        all.position(|(field, entry)| {
            let is_place = |option: &Choice| option.at.is_some() || !option.words.is_empty();
            matches!(entry, Entry::Choice(_)) && field.options.iter().any(is_place)
        })
    }

    /// Puts it where it belongs, unless somebody has chosen that themselves: on a list for what it is, such as something to
    /// buy, and on one that those who do it can see.
    pub(crate) fn belong(&mut self) {
        let Some(list) = self.list().filter(|_| !self.is_list_chosen) else { return };
        let Entry::Choice(now) = self.fields[list] else { return };
        let options = &self.form.fields[list].options;
        let place_of = |value: &String| options.iter().position(|option| option.value == *value);
        let usual = self.moved_from.as_ref().map_or(now, place_of);
        let named = self.understood.as_ref().and_then(|known| known.list.as_ref()).and_then(place_of);
        let sees = self.fields.iter().zip(&self.form.fields).find_map(|(entry, field)| {
            let Entry::People(picked) = entry else { return None };
            picked.iter().find_map(|at| field.options.get(*at)?.at)
        });
        let to = match sees {
            None => named.or(usual),
            Some(at) => {
                let fits = |index: &usize| options.get(*index).is_some_and(|option| option.at == Some(at));
                let is_plain = |index: &usize| fits(index) && options[*index].words.is_empty();
                let mut all = 0..options.len();
                named
                    .filter(fits)
                    .or(usual.filter(fits))
                    .or_else(|| all.clone().find(is_plain))
                    .or_else(|| all.find(fits))
            }
            .or(usual),
        };
        let value = usual.and_then(|usual| options.get(usual)).map(|option| option.value.clone()).unwrap_or_default();
        self.moved_from = (to != usual).then_some(value);
        self.fields[list] = Entry::Choice(to);
    }

    /// Somebody chose where it goes. Those who cannot see it there don't do it either.
    pub(crate) fn chose_list(&mut self, list: usize) {
        if self.list() != Some(list) {
            return;
        }
        (self.is_list_chosen, self.moved_from) = (true, None);
        let Entry::Choice(Some(picked)) = self.fields[list] else { return };
        let at = self.form.fields[list].options.get(picked).and_then(|option| option.at);
        for (field, entry) in self.form.fields.iter().zip(&mut self.fields) {
            if let Entry::People(picked) = entry {
                let sees =
                    |one: &usize| field.options.get(*one).is_some_and(|option| option.at.is_none() || option.at == at);
                picked.retain(sees);
            }
        }
    }
}

/// How several people share something.
struct Sharing {
    /// The place of the field for it.
    field: usize,
    how: Turns,
    /// Who does it when. Nothing if it does not repeat.
    words: Option<String>,
}

impl Sharing {
    fn sentences(&self) -> impl Iterator<Item = SharedString> + use<> {
        let words = match &self.words {
            None => vec!["Everyone does it together. To take turns, choose how often it repeats.".into()],
            // That is all there is to say.
            Some(_) if self.how == Turns::Together => vec![what_it_does(self.how).into()],
            Some(words) => vec![words.clone().into(), what_it_does(self.how).into()],
        };
        words.into_iter()
    }
}

fn how_in_words(names: &[String], how: Turns, days: &[Date]) -> String {
    match how {
        Turns::Together => format!("{} together, each time.", together(names)),
        Turns::Fair | Turns::Fixed => format!("{}.", one_by_one(names, days, ZonedDateTime::now().date())),
    }
}

/// The value of the option that someone means who types this, because it is on that list anyway.
pub(crate) fn option_for(text: &str, options: &[Choice]) -> Option<String> {
    let text = text.to_lowercase();
    let is_meant = |option: &&Choice| {
        let before = option.words.iter().filter(|word| word.ends_with(' '));
        let what = before.filter_map(|word| text.trim_start().strip_prefix(word.as_str())).next().unwrap_or(&text);
        let is_known = |thing: &str| {
            let thing = without_amount(thing.trim());
            let is = |word: &String| {
                *word == thing || word.strip_suffix('s') == Some(thing) || thing.strip_suffix('s') == Some(word)
            };
            !thing.is_empty() && option.words.iter().any(is)
        };
        let is_all_known = |things: &str| {
            let parts = [" and ", " og ", " & "]
                .iter()
                .fold(vec![things], |parts, and| parts.into_iter().flat_map(|part| part.split(and)).collect());
            is_known(things) || parts.into_iter().all(is_known)
        };
        let mut things = what.split([',', ';']).map(|thing| {
            let thing = thing.trim();
            ["and ", "og "].iter().find_map(|and| thing.strip_prefix(and)).unwrap_or(thing)
        });
        !option.words.is_empty() && things.all(is_all_known)
    };
    options.iter().find(is_meant).map(|option| option.value.clone())
}

/// Of `2 l milk`, that is the milk.
fn without_amount(thing: &str) -> &str {
    const UNITS: &[&str] = &[
        "x", "l", "dl", "kg", "g", "liter", "liters", "litre", "litres", "pack", "packs", "of", "pakke", "pakker",
        "stk",
    ];
    let rest = thing.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | ',' | '½'));
    if rest.len() == thing.len() {
        return thing;
    }
    let mut rest = rest.trim_start();
    while let Some((_, after)) = rest.split_once(' ').filter(|(unit, _)| UNITS.contains(unit)) {
        rest = after.trim_start();
    }
    rest
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn it_says_whose_turn_it_will_be() {
        let today = date(2026, 12, 27);
        let days = [date(2026, 12, 27), date(2027, 1, 3), date(2027, 1, 10)];
        let names = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>();
        let two = names(&["You", "Alice"]);
        assert_eq!(one_by_one(&two, &days, today), "You on Sun 27 Dec, Alice on Sun 3 Jan 2027, then you again");
        assert_eq!(one_by_one(&two, &[], today), "You first, then Alice, then you again");
        assert_eq!(one_by_one(&two, &days[..1], today), "You on Sun 27 Dec");
        let four = names(&["Emma", "You", "Leo", "Alice"]);
        assert_eq!(
            one_by_one(&four, &days, today),
            "Emma on Sun 27 Dec, You on Sun 3 Jan 2027, Leo on Sun 10 Jan 2027, and so on"
        );
    }

    #[test]
    fn what_is_on_a_list_anyway_goes_there() {
        let words = ["buy ", "milk", "eggs", "bread", "salt", "pepper", "mac and cheese"];
        let options = serde_json::json!(["tasks", { "value": "shopping", "label": "Shopping", "words": words }]);
        let options: Vec<Choice> = serde_json::from_value(options).unwrap();
        for text in
            ["Milk", "buy milk", "Milk, eggs and bread", "2 l milk", "3 eggs", "Egg", "mac and cheese, salt & pepper"]
        {
            assert_eq!(option_for(text, &options).as_deref(), Some("shopping"), "{text}");
        }
        for text in ["", "Buy a present for Emma", "Milk the cow", "Buy", "eggs and a surprise", "buy "] {
            assert_eq!(option_for(text, &options), None, "{text}");
        }
    }
}
