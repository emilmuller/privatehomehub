//! Skills and instructions that others wrote, before they become a part of the hub: what is in there, every word of it,
//! and what somebody wants to have.

use std::collections::BTreeSet;

use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, Pixels, SharedString, Window, div, px};
use hub_app::{
    Account, AskHub, INSTRUCTIONS, Reference, SKILLS, failure, go_to, online, seen_by_means, visible_to,
    words::{capital, sentence, size},
};
use hub_client::protocol::{
    Audience,
    skills::{AddSkills, AddedSkill, Adding, InstructionsOffer, Package, SkillOffer},
};
use hub_elements_ui::{links::safe_links, look::markdown};
use hub_ui::{
    ActiveStyle, Button, CARD_EDGE, Card, DetailRows, Details, FormGroup, Icon, Kind, Notice, Reachable, StyledText,
    Tone, close_dialog, dialog_buttons, dialog_content_above, edges, form_words, letter_tile, on_off, open_dialog, row,
    section, short_row, smooth,
};

use crate::{add::add, look::where_it_goes, sign_in::head};

pub const WIDTH: f32 = 600.;
/// Longer texts scroll by themselves, so that everything else stays near.
const TALLEST: f32 = 340.;

/// How high the choice is of who sees it, with the gap above it. It stays in view, because nobody should miss it.
const AUDIENCE: Pixels = px(96.);

pub struct Review {
    package: Package,
    /// The paths of what somebody wants.
    picked: BTreeSet<String>,
    audience: Audience,
    shown: Shown,
    /// How often something else was shown, for the movement between.
    turns: usize,
    is_adding: bool,
    trouble: Option<SharedString>,
}

enum Shown {
    All,
    One { path: String, text: Entity<TextViewState> },
    File { of: String, path: String, text: Option<Result<Option<SharedString>, SharedString>> },
    Added(Vec<AddedSkill>),
}

/// Shows what is in there, and adds what somebody picks.
pub fn review(package: Package, window: &mut Window, cx: &mut App) {
    let title = match (&package.skills[..], &package.instructions[..]) {
        ([_], []) => "Add skill",
        ([], [_]) => "Add instructions",
        _ => "Add skills",
    };
    open_dialog(title, px(WIDTH), move |_, cx| cx.new(|cx| Review::new(package, cx)), window, cx);
}

impl Review {
    pub fn new(package: Package, cx: &mut Context<Self>) -> Self {
        let skills: Vec<&String> = package.skills.iter().map(|skill| &skill.path).collect();
        let instructions: Vec<&String> = package.instructions.iter().map(|one| &one.path).collect();
        // Of many, nobody wants all. Instructions next to skills are mostly about the place where both are from.
        let picked: BTreeSet<String> = match (&skills[..], &instructions[..]) {
            ([only], _) | ([], [only]) => BTreeSet::from([(*only).clone()]),
            _ => BTreeSet::new(),
        };
        let is_one = skills.len() + instructions.len() == 1 && package.servers.is_empty();
        let only = skills.first().or(instructions.first()).map(|path| (*path).clone()).filter(|_| is_one);
        let mut this = Self {
            package,
            picked,
            audience: Audience::Private,
            shown: Shown::All,
            turns: 0,
            is_adding: false,
            trouble: None,
        };
        if let Some(path) = only {
            this.open(path, cx);
        }
        this
    }

    fn is_one(&self) -> bool {
        self.package.skills.len() + self.package.instructions.len() == 1 && self.package.servers.is_empty()
    }

    fn show(&mut self, shown: Shown, cx: &mut Context<Self>) {
        self.shown = shown;
        self.turns += 1;
        cx.notify();
    }

    fn skill(&self, path: &str) -> Option<&SkillOffer> {
        self.package.skills.iter().find(|skill| skill.path == path)
    }

    fn instructions(&self, path: &str) -> Option<&InstructionsOffer> {
        self.package.instructions.iter().find(|one| one.path == path)
    }

    /// Whether there are skills among what somebody picked, and whether there are instructions. Those that only apply
    /// sometimes are skills once they are here.
    fn kinds(&self) -> (bool, bool) {
        let always = |path: &String| self.instructions(path).is_some_and(|one| one.when.is_none());
        (self.picked.iter().any(|path| !always(path)), self.picked.iter().any(always))
    }

    fn open(&mut self, path: String, cx: &mut Context<Self>) {
        let skill = self.skill(&path).map(|skill| skill.text.clone());
        let Some(text) = skill.or(self.instructions(&path).map(|one| one.text.clone())) else { return };
        let text = cx.new(|cx| TextViewState::markdown(&text, cx));
        self.show(Shown::One { path, text }, cx);
    }

    fn open_file(&mut self, of: String, path: String, cx: &mut Context<Self>) {
        // The files of a skill are next to its text.
        let folder = of.rsplit_once('/').map_or(String::new(), |(folder, _)| format!("{folder}/"));
        let (session, id, whole) = (Account::session(cx), self.package.id, format!("{folder}{path}"));
        let answer = online(cx, async move { session.package_file(id, &whole).await });
        self.show(Shown::File { of, path: path.clone(), text: None }, cx);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                if let Shown::File { path: shown, text, .. } = &mut this.shown
                    && *shown == path
                {
                    *text = Some(answer.map(|text| text.map(Into::into)).map_err(|error| failure(&error, cx)));
                    cx.notify();
                }
            })
        })
        .detach();
    }

    fn pick(&mut self, path: &str, is_wanted: bool, cx: &mut Context<Self>) {
        match is_wanted {
            true => self.picked.insert(path.to_owned()),
            false => self.picked.remove(path),
        };
        self.trouble = None;
        cx.notify();
    }

    fn add(&mut self, cx: &mut Context<Self>) {
        if self.is_adding || self.picked.is_empty() {
            return;
        }
        (self.is_adding, self.trouble) = (true, None);
        let picked = AddSkills { paths: self.picked.iter().cloned().collect(), audience: self.audience };
        let (session, id) = (Account::session(cx), self.package.id);
        cx.ask(async move { session.add_skills(id, &picked).await }, |this, answer, cx| {
            this.is_adding = false;
            match answer {
                Ok(added) => this.show(Shown::Added(added), cx),
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
        cx.notify();
    }

    /// Whose it is and which one, under the name.
    fn whose(&self) -> SharedString {
        let whose = self.package.publisher.as_ref().map(|publisher| format!("Published by {publisher}"));
        let version = self.package.version.as_ref().map(|version| format!("version {version}"));
        let words: Vec<_> = whose.into_iter().chain(version).collect();
        if words.is_empty() { "From your computer".into() } else { words.join(", ").into() }
    }

    fn link(&self) -> Option<AnyElement> {
        let link = self.package.link.clone()?;
        let button = Button::new("link", "Open website").kind(Kind::Subtle).icon(Icon::Globe);
        Some(button.on_click(move |_, _, cx| cx.open_url(&link)).into_any_element())
    }

    /// Whether somebody wants it.
    fn switch(&self, path: &str, name: &str, cx: &mut Context<Self>) -> AnyElement {
        let to_pick = path.to_owned();
        let pick = cx.listener(move |this, wanted: &bool, _, cx| this.pick(&to_pick, *wanted, cx));
        on_off(
            SharedString::from(format!("pick-{path}")),
            format!("Add {name}"),
            self.picked.contains(path),
            cx,
            move |on, window, cx| pick(&on, window, cx),
        )
        .into_any_element()
    }

    /// One thing in the list, with a switch for whether somebody wants it.
    fn line(
        &self,
        path: &str,
        name: &str,
        about: String,
        has_warnings: bool,
        (is_first, is_last): (bool, bool),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = cx.style();
        let icon = if has_warnings {
            Icon::Warning.size(px(20.)).text_color(style.colors.waiting_text)
        } else {
            Icon::Idea.size(px(20.)).text_color(style.colors.text)
        };
        let to_open = path.to_owned();
        // It has clicks of its own.
        let switch = div()
            .id(SharedString::from(format!("switch-{path}")))
            .child(self.switch(path, name, cx))
            .on_click(|_, _, cx: &mut App| cx.stop_propagation());
        div()
            .id(SharedString::from(format!("open-{path}")))
            .map(|this| edges(this, is_first, is_last, &style))
            .hover(|this| this.bg(style.colors.subtle_hover))
            .as_button(name.to_owned(), cx)
            .on_click(cx.listener(move |this, _, _, cx| this.open(to_open.clone(), cx)))
            .child(short_row(icon, name.to_owned(), about, vec![switch.into_any_element()], is_first, cx))
            .into_any_element()
    }

    fn all(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let package = &self.package;
        let skills: Vec<_> = package.skills.iter().enumerate().collect();
        let skills: Vec<_> = skills
            .into_iter()
            .map(|(index, one)| {
                self.line(
                    &one.path,
                    &name(&one.name),
                    one.about.clone(),
                    !one.warnings.is_empty(),
                    ends(index, package.skills.len()),
                    cx,
                )
            })
            .collect();
        let instructions: Vec<_> = package.instructions.iter().enumerate().collect();
        let instructions: Vec<_> = instructions
            .into_iter()
            .map(|(index, one)| {
                self.line(
                    &one.path,
                    &one.name,
                    applies(one),
                    !one.warnings.is_empty(),
                    ends(index, package.instructions.len()),
                    cx,
                )
            })
            .collect();
        let servers = package.servers.iter().enumerate().map(|(index, offer)| {
            let (offer, words) = (offer.clone(), where_it_goes(offer));
            let (tile, name) = (letter_tile(&offer.name, px(32.), cx), offer.name.clone());
            let button = Button::new(("server", index), "Add");
            let button = button.on_click(move |_, window, cx| add(offer.clone(), window, cx));
            row(tile, name, words, vec![button.into_any_element()], index == 0, cx).into_any_element()
        });
        let servers: Vec<_> = servers.collect();
        let part = |title: &str, words: &str, rows: Vec<AnyElement>, cx: &App| {
            (!rows.is_empty()).then(|| {
                let rows = Card::new().flush().children(rows);
                section(title.to_owned(), words.to_owned(), cx).pt_0().child(rows)
            })
        };
        let left_out = (!package.left_out.is_empty()).then(|| {
            let all = package.left_out.iter().map(|one| div().text_note(&style).child(format!("• {one}")));
            let title = div().text_strong(&style).child("Your hub can't use everything in here");
            div().flex().flex_col().gap(px(4.)).px(CARD_EDGE).child(title).children(all)
        });
        div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(head(&package.name, package.name.clone(), self.whose(), cx))
            .children(package.about.clone().map(|about| div().text_body(&style).child(about)))
            .children(part("Skills", "Your assistant reads a skill when the work fits it.", skills, cx))
            .children(part("Instructions", "Rules for how your assistant works.", instructions, cx))
            .children(part("Connectors", "Services that the skills use.", servers, cx))
            .children(left_out)
            .children(self.link().map(|link| div().flex().child(link)))
            .into_any_element()
    }

    fn one(&self, path: &str, text: &Entity<TextViewState>, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let (title, applies, warnings) = match (self.skill(path), self.instructions(path)) {
            (Some(skill), _) => (name(&skill.name), when(skill), &skill.warnings),
            (None, Some(one)) => (one.name.clone(), applies(one), &one.warnings),
            (None, None) => return div().into_any_element(),
        };
        let warnings = warnings.iter().map(|warning| Notice::new(Tone::Caution, warning.clone()));
        let words = safe_links(TextView::new(text))
            .selectable(true)
            .style(markdown(&style, cx))
            .text_reading(&style)
            .text_color(style.colors.text);
        let words = div().id("words").max_h(px(TALLEST)).overflow_y_scroll().p(px(16.)).child(words);
        let files = self.skill(path).filter(|skill| !skill.files.is_empty()).map(|skill| {
            let rows = skill.files.iter().enumerate().map(|(index, file)| {
                let (of, open) = (path.to_owned(), file.path.clone());
                let icon = if file.is_program { Icon::Named("code") } else { Icon::File };
                let kind = if file.is_program { "Program, " } else { "" };
                let about = format!("{kind}{}", size(file.size as i64));
                let icon = icon.size(px(18.)).text_color(style.colors.text_secondary);
                div()
                    .id(("file", index))
                    .map(|this| edges(this, index == 0, index + 1 == skill.files.len(), &style))
                    .hover(|this| this.bg(style.colors.subtle_hover))
                    .as_button(file.path.clone(), cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.open_file(of.clone(), open.clone(), cx)))
                    .child(row(icon, file.path.clone(), about, vec![], index == 0, cx))
            });
            let rows: Vec<_> = rows.collect();
            let words = match skill.files.iter().any(|file| file.is_program) {
                true => {
                    "Your assistant can read these files. It runs the programs on your computer, with the same \
                     permissions as everything else that it runs there."
                }
                false => "Your assistant can read these files when it needs them.",
            };
            section("Files", words, cx).pt_0().child(Card::new().flush().children(rows))
        });
        let has_details =
            |skill: &&SkillOffer| skill.license.is_some() || skill.needs.is_some() || skill.version.is_some();
        let details = self.skill(path).filter(has_details).map(|skill| {
            let text = |words: &Option<String>| words.clone().map(|words| div().child(words).into_any_element());
            let rows = DetailRows::new().row("License", text(&skill.license)).row("Compatibility", text(&skill.needs));
            Details::new("details", rows.row("Version", text(&skill.version)))
        });
        // The same switch as in the list, so that nobody has to go back for it once they have read this.
        let switch = (!self.is_one()).then(|| self.switch(path, &title, cx));
        let head = div().min_w_0().flex_1().child(head(&title, title.clone(), self.whose(), cx));
        let head = div().flex().items_center().gap(px(16.)).pr(CARD_EDGE).child(head).children(switch);
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(head)
            .children(warnings)
            .child(div().text_body(&style).child(applies))
            .child(Card::new().flush().child(words))
            .children(files)
            .children(details)
            .when(self.is_one(), |this| this.children(self.link().map(|link| div().flex().child(link))))
            .into_any_element()
    }

    fn file(&self, path: &str, text: Option<&Result<Option<SharedString>, SharedString>>, cx: &App) -> AnyElement {
        let style = cx.style();
        let words = match text {
            None => None,
            Some(Ok(Some(text))) => Some(div().text_code(&style).child(text.clone())),
            Some(Ok(None)) => Some(div().text_note(&style).child("This file isn't text, so there's nothing to read.")),
            Some(Err(why)) => Some(div().text_note(&style).child(why.clone())),
        };
        let words = div().id("file").h(px(TALLEST + 80.)).overflow_y_scroll().p(px(16.)).children(words);
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(div().text_strong(&style).child(path.to_owned()))
            .child(Card::new().flush().child(words))
            .into_any_element()
    }

    fn done(&self, added: &[AddedSkill], cx: &App) -> AnyElement {
        let place = match self.kinds() {
            (true, false) => "Skills",
            (false, _) => "Instructions",
            (true, true) => "Skills and Instructions",
        };
        let (title, words) = what_changed(added, place);
        div().flex().flex_col().gap(px(12.)).child(head(&self.package.name, title, words, cx)).into_any_element()
    }

    /// Who else uses it, and what that means.
    fn audience(&self, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.weak_entity();
        let audience = visible_to("audience", self.audience, cx, move |audience, _, cx| {
            let _ = this.update(cx, |this, cx| {
                this.audience = audience;
                cx.notify();
            });
        });
        let means = match self.audience {
            Audience::Private => seen_by_means(self.audience, cx),
            _ => format!("{} Their assistants use it too.", seen_by_means(self.audience, cx)).into(),
        };
        let audience = div().w_full().child(audience).child(form_words(means, cx));
        FormGroup::new().child(audience).into_any_element()
    }

    fn buttons(&self, cx: &mut Context<Self>) -> AnyElement {
        if let Shown::Added(added) = &self.shown {
            let page = added.first().filter(|_| added.len() == 1).map(|one| one.page);
            let audience = self.audience;
            let (kind, name, list) = match (self.kinds(), page.is_some()) {
                ((false, _), _) => ("instructions", "Open instructions", INSTRUCTIONS),
                (_, true) => ("skill", "Open skill", SKILLS),
                (_, false) => ("skill", "Open skills", SKILLS),
            };
            let open = Button::new("open", name);
            let open = open.on_click(move |_, window, cx| {
                close_dialog(window, cx);
                let page = page.map(|id| Reference {
                    source: "wiki".into(),
                    id,
                    kind: kind.into(),
                    part: None,
                    at: None,
                    audience,
                    spot: None,
                });
                match page.and_then(|page| page.way(cx)) {
                    Some(go) => go(window, cx),
                    None => go_to(list, cx),
                }
            });
            let done = Button::new("done", "Done").primary().on_click(|_, window, cx| close_dialog(window, cx));
            return dialog_buttons(done, open, None, cx).into_any_element();
        }
        let back = match &self.shown {
            Shown::File { of, .. } => Some(Some(of.clone())),
            Shown::One { .. } if !self.is_one() => Some(None),
            _ => None,
        };
        let back = back.map(|to| {
            let back = cx.listener(move |this, _, _, cx| match to.clone() {
                Some(path) => this.open(path, cx),
                None => this.show(Shown::All, cx),
            });
            Button::new("back", "Back").leads_back().icon(Icon::Back).on_click(back).into_any_element()
        });
        let words = match self.picked.len() {
            0 | 1 => "Add".to_owned(),
            many => format!("Add {many}"),
        };
        let nothing = self.picked.is_empty().then(|| "Turn on what you want to add".to_owned());
        let add = Button::new("add", words)
            .primary()
            .busy(self.is_adding)
            .needs(nothing)
            .on_click(cx.listener(|this, _, _, cx| this.add(cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        dialog_buttons(add, cancel, back, cx).into_any_element()
    }
}

/// Whether something is the first one in a list, and whether it is the last one.
fn ends(index: usize, all: usize) -> (bool, bool) {
    (index == 0, index + 1 == all)
}

/// `Write letters` for `write-letters`.
fn name(name: &str) -> String {
    capital(&name.replace(['-', '_'], " "))
}

/// What the hub has done with what somebody picked, as a title and a sentence. `place` is where it is now.
fn what_changed(added: &[AddedSkill], place: &str) -> (String, String) {
    if let [one] = added {
        let name = name(&one.name);
        return match one.how {
            Adding::New => (
                format!("{name} added"),
                format!("It's under {place} now, where you can change it and see earlier versions."),
            ),
            Adding::Updated => (format!("{name} updated"), "Your own changes to it are still there.".into()),
            Adding::Same => (format!("{name} is up to date"), "You already have this version.".into()),
        };
    }
    let kinds = [(Adding::New, "added"), (Adding::Updated, "updated"), (Adding::Same, "already up to date")];
    let counts = kinds.map(|(how, word)| (added.iter().filter(|one| one.how == how).count(), word));
    let title: Vec<String> =
        counts.iter().filter(|(count, _)| *count > 0).map(|(n, word)| format!("{n} {word}")).collect();
    (title.join(", "), format!("They're under {place}, where you can change them and see earlier versions."))
}

/// When the assistant reads it, as a sentence.
fn when(skill: &SkillOffer) -> String {
    match skill.is_only_on_request {
        true => format!("{} Your assistant only uses it when you ask for it.", sentence(&skill.about)),
        false => skill.about.clone(),
    }
}

fn applies(instructions: &InstructionsOffer) -> String {
    match &instructions.when {
        None => "Your assistant follows these in every chat.".into(),
        Some(when) => format!("Your assistant follows these when it fits: {when}"),
    }
}

impl Render for Review {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match &self.shown {
            Shown::All => self.all(cx),
            Shown::One { path, text } => {
                let (path, text) = (path.clone(), text.clone());
                self.one(&path, &text, cx)
            }
            Shown::File { path, text, .. } => self.file(path, text.as_ref(), cx),
            Shown::Added(added) => self.done(added, cx),
        };
        let has_audience = matches!(self.shown, Shown::All | Shown::One { .. });
        let audience = has_audience.then(|| self.audience(cx));
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(dialog_content_above(
                if audience.is_some() { AUDIENCE } else { px(0.) },
                div().id(("package", self.turns)).child(content),
                window,
                cx,
            ))
            .children(audience)
            .child(smooth("trouble").children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words))))
            .child(self.buttons(cx))
    }
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    #[test]
    fn it_says_what_is_different_now() {
        let one = |name: &str, how| AddedSkill { page: Uuid::nil(), name: name.into(), how };
        let (title, words) = what_changed(&[one("write-letters", Adding::New)], "Skills");
        assert_eq!(title, "Write letters added");
        assert!(words.starts_with("It's under Skills now"), "{words}");
        assert_eq!(what_changed(&[one("Maps", Adding::Same)], "Skills").0, "Maps is up to date");
        let several = [one("A", Adding::New), one("B", Adding::Same), one("C", Adding::New)];
        assert_eq!(what_changed(&several, "Skills").0, "2 added, 1 already up to date");
    }
}
