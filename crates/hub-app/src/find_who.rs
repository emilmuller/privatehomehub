//! Finding somebody by name or email address, such as for a photo or an event: those who live here, and the contacts that
//! whoever looks can see.

use std::rc::Rc;

use gpui_kit::component::popover::Popover;
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, Role, ScrollHandle, SharedString,
    Subscription, Window,
    component::{
        input::{InputEvent, InputState, MoveDown, MoveUp},
        tooltip::Tooltip,
    },
    div, px,
};
use hub_client::protocol::{
    Audience,
    contacts::{CONTACTS, Contact, Contacts, Way, Ways},
    mail::is_address,
};
use hub_ui::{ActiveStyle, Avatar, Button, Field, Icon, Notice, Scrolls, StyledText, Tone, flyout, high};
use uuid::Uuid;

use crate::{HomePeople, Loaded, ask_hub, seen_by_icon, seen_by_whom, words::capital};

/// Somebody to choose.
#[derive(Clone, Debug, PartialEq)]
pub struct Known {
    pub id: Uuid,
    pub name: SharedString,
    /// Who can see them, if they are a contact. Everyone at home knows those who live here.
    pub contact: Option<Audience>,
    /// What a contact has to do with the family, or the address by which somebody finds them.
    about: SharedString,
}

impl Known {
    fn contact(contact: &Contact) -> Self {
        Self {
            id: contact.id,
            name: contact.name.clone().into(),
            contact: Some(contact.audience),
            about: contact.about.lines().next().unwrap_or_default().to_owned().into(),
        }
    }

    /// Whether each of these begins one of the words in the name.
    fn is_called(&self, words: &[String]) -> bool {
        let name = self.name.to_lowercase();
        words.iter().all(|word| name.split_whitespace().any(|part| part.starts_with(word)))
    }
}

/// Somebody was chosen.
pub struct WhoPicked(pub Known);

/// A field for a name, and everybody below it whom the words in it can mean. A name that nobody has can become a contact.
pub struct FindWho {
    words: Entity<InputState>,
    contacts: Loaded<Contacts>,
    /// They are there already.
    without: Vec<Uuid>,
    /// Where the arrow keys are.
    at: Option<usize>,
    /// Why somebody new could not be added.
    trouble: Option<SharedString>,
    /// It stands on its button, so the field would move if the list got shorter.
    keeps_height: bool,
    scroll: ScrollHandle,
    _typing: Subscription,
}

impl EventEmitter<WhoPicked> for FindWho {}

impl Focusable for FindWho {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.words.focus_handle(cx)
    }
}

/// What a row stands for.
enum Row {
    Known(Known),
    New(New),
}

/// Somebody who is not in the contacts yet.
#[derive(Debug, Clone, PartialEq)]
struct New {
    name: String,
    /// If that is what somebody has entered.
    address: Option<String>,
}

impl New {
    fn read(typed: &str) -> Self {
        // As mail programs write it: `Kari Berg <kari@example.com>`.
        let (name, address) = match typed.strip_suffix('>').and_then(|typed| typed.rsplit_once('<')) {
            Some((name, address)) => (name.trim().trim_matches('"').trim(), address.trim()),
            None => ("", typed),
        };
        let is_whole = address.rsplit_once('.').is_some_and(|(_, end)| end.len() > 1);
        match is_address(address) && is_whole {
            true if name.is_empty() => Self { name: name_in(address), address: Some(address.into()) },
            true => Self { name: name.into(), address: Some(address.into()) },
            false => Self { name: typed.into(), address: None },
        }
    }

    fn contact(self) -> Contact {
        let emails = self.address.into_iter().map(|value| Way { label: String::new(), value }).collect();
        Contact { name: self.name, ways: Ways { emails, ..Ways::default() }, ..Contact::new() }
    }
}

/// What somebody with this address is most likely called: `Kari Berg` for `kari.berg@example.com`, and `Smile` for
/// `post@smile.example`.
fn name_in(address: &str) -> String {
    /// Whoever reads the mail of a business.
    const DESKS: [&str; 10] =
        ["info", "post", "mail", "contact", "kontakt", "hello", "hei", "office", "admin", "support"];
    let (name, domain) = address.split_once('@').unwrap_or((address, ""));
    let name = name.split('+').next().unwrap_or(name);
    let name =
        if DESKS.contains(&name.to_lowercase().as_str()) { domain.rsplit('.').nth(1).unwrap_or(domain) } else { name };
    let parts = name.split(['.', '_', '-']).map(|part| part.trim_end_matches(|sign: char| sign.is_ascii_digit()));
    let parts: Vec<String> = parts.filter(|part| !part.is_empty()).map(capital).collect();
    if parts.is_empty() { address.into() } else { parts.join(" ") }
}

impl FindWho {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let words = cx.new(|cx| InputState::new(window, cx).placeholder("Search people"));
        let typing = cx.subscribe(&words, |this, _, event, cx| match event {
            InputEvent::Change => {
                (this.at, this.trouble) = (None, None);
                this.scroll.set_offset(Default::default());
                cx.notify();
            }
            InputEvent::PressEnter { .. } => {
                // Without a word, somebody has to point at one first.
                let has_words = !this.words.read(cx).value().trim().is_empty();
                if let Some(at) = this.at.or(has_words.then_some(0)) {
                    this.pick(at, cx);
                }
            }
            _ => {}
        });
        Loaded::follow(
            cx,
            &[CONTACTS, "entities"],
            |this: &mut Self| &mut this.contacts,
            |session| async move { session.contacts().await },
        );
        Self {
            words,
            contacts: Loaded::Loading,
            without: Vec::new(),
            at: None,
            trouble: None,
            keeps_height: false,
            scroll: ScrollHandle::new(),
            _typing: typing,
        }
    }

    /// Begins anew. `without` are those who are there already.
    pub fn start(&mut self, without: Vec<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        (self.without, self.at, self.trouble) = (without, None, None);
        self.scroll.set_offset(Default::default());
        self.words.update(cx, |words, cx| words.set_value("", window, cx));
        cx.notify();
    }

    fn rows(&self, cx: &App) -> Vec<Row> {
        let typed = self.words.read(cx).value().split_whitespace().collect::<Vec<_>>().join(" ");
        let words: Vec<String> = typed.split(' ').filter(|word| !word.is_empty()).map(str::to_lowercase).collect();
        let at_home = HomePeople::all(cx).iter().map(|person| Known {
            id: person.id,
            name: person.name.clone().into(),
            contact: None,
            about: SharedString::default(),
        });
        let contacts = || self.contacts.ready().into_iter().flat_map(|all| &all.contacts);
        // Each is there once, by the name or else by the address.
        let found = contacts().map(|contact| {
            let known = Known::contact(contact);
            let is_at = |way: &&Way| !typed.is_empty() && way.value.to_lowercase().contains(&typed.to_lowercase());
            match contact.ways.emails.iter().find(is_at).filter(|_| !known.is_called(&words)) {
                Some(way) => (Known { about: way.value.clone().into(), ..known }, true),
                None => (known, false),
            }
        });
        let new = New::read(&typed);
        let is_there = match &new.address {
            Some(address) => {
                contacts().flat_map(|one| &one.ways.emails).any(|way| way.value.eq_ignore_ascii_case(address))
            }
            None => {
                let mut names = HomePeople::all(cx).iter().map(|one| &one.name).chain(contacts().map(|one| &one.name));
                names.any(|name| name.to_lowercase() == typed.to_lowercase())
            }
        };
        let fits =
            |(known, is_at): &(Known, bool)| !self.without.contains(&known.id) && (*is_at || known.is_called(&words));
        let all = at_home.map(|known| (known, false)).chain(found);
        let mut rows: Vec<Row> = all.filter(fits).map(|(known, _)| Row::Known(known)).collect();
        if !typed.is_empty() && !is_there && self.contacts.ready().is_some() {
            rows.push(Row::New(new));
        }
        rows
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.rows(cx).len() as isize;
        if count > 0 {
            let to = self.at.map_or(if by > 0 { 0 } else { count - 1 }, |at| (at as isize + by).rem_euclid(count));
            self.at = Some(to as usize);
            self.scroll.scroll_to_item(to as usize);
            cx.notify();
        }
    }

    fn pick(&mut self, index: usize, cx: &mut Context<Self>) {
        match self.rows(cx).into_iter().nth(index) {
            Some(Row::Known(known)) => cx.emit(WhoPicked(known)),
            Some(Row::New(new)) => {
                let contact = new.contact();
                let known = Known::contact(&contact);
                let saved = ask_hub(async move |session| session.save_contact(&contact).await, cx);
                cx.spawn(async move |this, cx| {
                    let saved = saved.await;
                    let _ = this.update(cx, |this, cx| {
                        match saved {
                            Ok(()) => cx.emit(WhoPicked(known)),
                            Err(trouble) => this.trouble = Some(trouble),
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            None => {}
        }
    }

    fn row(&self, index: usize, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let (picture, name, about) = match row {
            Row::Known(known) => {
                let of = known.contact.is_none().then_some(known.id);
                let picture = Avatar::new(known.name.clone()).of(of).size(px(28.)).into_any_element();
                (picture, known.name.clone(), known.about.clone())
            }
            Row::New(New { name, .. }) => {
                let icon = Icon::PersonAdd.size(px(18.)).text_color(c.accent_text);
                let picture = div().w(px(28.)).flex().justify_center().child(icon).into_any_element();
                (picture, format!("Add “{name}” to contacts").into(), "Only visible to you until you share it".into())
            }
        };
        let seen_by = match row {
            Row::Known(Known { contact: Some(audience), .. }) => Some(*audience),
            _ => None,
        };
        div()
            .id(("who", index))
            .role(Role::Button)
            .aria_label(name.clone())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .min_h(high(40.))
            .px(px(8.))
            .py(px(4.))
            .rounded(style.metrics.control_radius)
            .when(self.at == Some(index), |this| this.bg(c.subtle_hover))
            .hover(|this| this.bg(c.subtle_hover))
            .active(|this| this.bg(c.subtle_pressed))
            .on_click(cx.listener(move |this, _, _, cx| this.pick(index, cx)))
            .child(picture)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_body(&style).truncate().child(name))
                    .when(!about.is_empty(), |this| this.child(div().text_caption(&style).truncate().child(about))),
            )
            .children(seen_by.map(|audience| {
                let words = format!("Visible to: {}", seen_by_whom(audience, cx));
                div()
                    .id(("seen-by", index))
                    .tooltip(move |window, cx| Tooltip::new(words.clone()).build(window, cx))
                    .child(seen_by_icon(audience).size(px(14.)).text_color(c.text_tertiary))
            }))
            .into_any_element()
    }
}

impl Render for FindWho {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let rows = self.rows(cx);
        // A heading says where those begin who do not live here.
        let is_contact = |row: &Row| matches!(row, Row::Known(Known { contact: Some(_), .. }));
        let first = rows.iter().position(is_contact);
        let list: Vec<AnyElement> = rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let heading = (Some(index) == first)
                    .then(|| div().px(px(8.)).pt(px(8.)).pb(px(2.)).text_caption(&style).child("Contacts"));
                // One for each, so that the arrow keys can bring it into view.
                div().flex().flex_col().flex_none().children(heading).child(self.row(index, row, cx)).into_any_element()
            })
            .collect();
        let nothing = list.is_empty().then(|| {
            let words = div().px(px(8.)).py(px(12.)).text_caption(&style);
            words.child(if self.contacts.ready().is_some() {
                "Enter a name or email address to add someone"
            } else {
                "Loading…"
            })
        });
        div()
            .w(px(288.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                cx.stop_propagation();
                this.step(1, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                cx.stop_propagation();
                this.step(-1, cx);
            }))
            .child(Field::new(&self.words, "Search people").bare().icon(Icon::Search))
            .child(
                div()
                    .id("everybody")
                    .flex()
                    .flex_col()
                    .mx(px(-6.))
                    .max_h(px(300.))
                    .when(self.keeps_height, |this| this.h(px(300.)))
                    .scrolls()
                    .track_scroll(&self.scroll)
                    .children(list)
                    .children(nothing),
            )
            .children(self.trouble.clone().map(|words| Notice::new(Tone::Caution, words)))
    }
}

type Without = Rc<dyn Fn(&App) -> Vec<Uuid>>;

/// A button that opens [`FindWho`], and closes it once somebody is chosen.
pub struct AddWho {
    button: Rc<dyn Fn() -> Button>,
    anchor: Anchor,
    without: Without,
    find: Entity<FindWho>,
    is_open: bool,
}

impl EventEmitter<WhoPicked> for AddWho {}

impl AddWho {
    /// `without` says who is there already, each time somebody opens it.
    pub fn new(
        button: impl Fn() -> Button + 'static,
        anchor: Anchor,
        without: impl Fn(&App) -> Vec<Uuid> + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let goes_up = matches!(anchor, Anchor::BottomLeft | Anchor::BottomCenter | Anchor::BottomRight);
        let find = cx.new(|cx| FindWho { keeps_height: goes_up, ..FindWho::new(window, cx) });
        cx.subscribe(&find, |this, _, WhoPicked(known), cx| {
            this.is_open = false;
            cx.emit(WhoPicked(known.clone()));
            cx.notify();
        })
        .detach();
        Self { button: Rc::new(button), anchor, without: Rc::new(without), find, is_open: false }
    }
}

impl Render for AddWho {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let change = cx.listener(|this, open: &bool, window, cx| {
            this.is_open = *open;
            if *open {
                let without = (this.without)(cx);
                this.find.update(cx, |find, cx| find.start(without, window, cx));
            }
            cx.notify();
        });
        let find = self.find.clone();
        let popover: Popover = flyout("find-who", (self.button)(), self.anchor, move |_, _| find.clone(), cx);
        popover
            .open(self.is_open)
            .track_focus(&self.find.focus_handle(cx))
            .on_open_change(move |open, window, cx| change(open, window, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_enough_for_somebody_new() {
        let new = |name: &str, address: Option<&str>| New { name: name.into(), address: address.map(str::to_owned) };
        assert_eq!(New::read("Kari Berg"), new("Kari Berg", None));
        assert_eq!(New::read("kari@friends"), new("kari@friends", None));
        assert_eq!(New::read("kari.berg82@friends.example").name, "Kari Berg");
        assert_eq!(New::read("post@smile.example"), new("Smile", Some("post@smile.example")));
        assert_eq!(New::read("Kari <k@friends.example>"), new("Kari", Some("k@friends.example")));
        assert_eq!(name_in("82@friends.example"), "82@friends.example");
    }
}
