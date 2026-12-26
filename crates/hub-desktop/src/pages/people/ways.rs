//! How to reach somebody: what is known, to use it with a click, and the small window where people write it down.

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, ClipboardItem, Context, Div, Entity, SharedString, Window, div, px};
use hub_app::{Account, Loaded, ask_relation, did_not_work, failure, online, visible_to, your};
use hub_calendar_ui::read_birthday;
use hub_client::{
    Error, Session,
    protocol::{
        Audience, clean_name,
        contacts::{CONTACTS, Contact, Contacts, Introduce, KNOWN, KnownAs, Way, Ways},
        mail::Party,
    },
};
use hub_mail_ui::write_mail_to;
use hub_map_ui::{Wish, show_on_map};
use hub_ui::{
    ActiveStyle, Button, Field, Icon, LongField, Notice, Picked, Reachable, StyledText, Tone, close_dialog,
    dialog_buttons, dialog_content, menu, open_one_beside, smooth,
};
use uuid::Uuid;

use super::care::{A_DAY, NO_DAY};

/// What the hub says when contacts have to be fetched again.
pub const TOPICS: &[&str] = &["entities", CONTACTS, KNOWN];

/// Fetches them now, and whenever they change.
pub fn follow<V: 'static>(cx: &mut Context<V>, into: fn(&mut V) -> &mut Loaded<Contacts>) {
    Loaded::follow(cx, TOPICS, into, |session: Session| async move { session.contacts().await });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Phone,
    Email,
    Address,
    Link,
}

impl Kind {
    const ALL: [Self; 4] = [Self::Phone, Self::Email, Self::Address, Self::Link];

    fn name(self) -> &'static str {
        match self {
            Self::Phone => "Phone",
            Self::Email => "Email",
            Self::Address => "Address",
            Self::Link => "Website",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Phone => Icon::Phone,
            Self::Email => Icon::Named("mail"),
            Self::Address => Icon::Place,
            Self::Link => Icon::Link,
        }
    }

    fn example(self) -> &'static str {
        match self {
            Self::Phone => "+47 22 33 44 55",
            Self::Email => "nora@example.com",
            Self::Address => "Street, postal code and city",
            Self::Link => "www.example.com",
        }
    }

    fn of(self, ways: &Ways) -> &[Way] {
        match self {
            Self::Phone => &ways.phones,
            Self::Email => &ways.emails,
            Self::Address => &ways.addresses,
            Self::Link => &ways.links,
        }
    }

    fn of_mut(self, ways: &mut Ways) -> &mut Vec<Way> {
        match self {
            Self::Phone => &mut ways.phones,
            Self::Email => &mut ways.emails,
            Self::Address => &mut ways.addresses,
            Self::Link => &mut ways.links,
        }
    }

    /// Calls, writes, shows it on the map or opens the page.
    fn go(self, name: &str, value: &str, cx: &mut App) {
        match self {
            Self::Phone => {
                let number: String = value.chars().filter(|c| c.is_ascii_digit() || "+*#".contains(*c)).collect();
                cx.open_url(&format!("tel:{}", number.replace('#', "%23")));
            }
            Self::Email => write_mail_to(Party::new(name, value), cx),
            Self::Address => show_on_map(Wish::Search(value.to_owned().into()), cx),
            Self::Link if value.starts_with("http://") || value.starts_with("https://") => cx.open_url(value),
            Self::Link => cx.open_url(&format!("https://{value}")),
        }
    }

    fn deed(self) -> &'static str {
        match self {
            Self::Phone => "Call",
            Self::Email => "Send an email",
            Self::Address => "Show on the map",
            Self::Link => "Open",
        }
    }
}

/// All of them with their value, in the order in which people see them.
pub fn all(ways: &Ways) -> impl Iterator<Item = &Way> {
    Kind::ALL.into_iter().flat_map(|kind| kind.of(ways))
}

/// One line for each. A click uses it, and a button beside it copies it.
pub fn lines(name: &str, ways: &Ways, cx: &App) -> Div {
    let all = Kind::ALL.into_iter().flat_map(|kind| kind.of(ways).iter().map(move |way| (kind, way)));
    let lines = all.enumerate().map(|(index, (kind, way))| {
        let label = if way.label.is_empty() { kind.name().to_owned() } else { way.label.clone() };
        line(("way", index), kind, name, label, &way.value, cx)
    });
    div().flex().flex_col().gap(px(2.)).children(lines)
}

fn line(id: (&'static str, usize), kind: Kind, name: &str, label: String, value: &str, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let (whom, value) = (name.to_owned(), SharedString::from(value.to_owned()));
    let (copied, going) = (value.clone(), value.clone());
    let copy = Button::icon_only((SharedString::from(format!("copy-{}", id.0)), id.1), Icon::Copy, "Copy")
        .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copied.to_string())));
    let words = div()
        .flex_1()
        .min_w_0()
        .child(div().text_caption(&style).text_color(c.text_secondary).child(label))
        .child(div().text_body(&style).child(value.clone()));
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .child(
            div()
                .id(id)
                .role(gpui_kit::Role::Button)
                .aria_label(format!("{}: {value}", kind.deed()))
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(8.))
                .py(px(5.))
                .rounded(style.metrics.control_radius)
                .hover(|this| this.bg(c.subtle_hover))
                .active(|this| this.bg(c.subtle_pressed))
                .reachable(cx)
                .on_click(move |_, _, cx| kind.go(&whom, &going, cx))
                .child(kind.icon().size(px(18.)).text_color(c.accent_text))
                .child(words),
        )
        .child(copy)
}

/// What only whoever looks knows about somebody.
fn known(id: Uuid, contacts: &Contacts) -> Option<&KnownAs> {
    contacts.known.iter().find(|known| known.id == id)
}

/// What somebody is to whoever looks, such as `Your mother`.
pub fn relation(id: Uuid, contacts: &Contacts) -> Option<String> {
    your(&known(id, contacts)?.relation)
}

/// The addresses that whoever looks has said in Mail are theirs. Nobody else sees those.
pub fn own_lines(id: Uuid, name: &str, contacts: &Contacts, cx: &App) -> Option<Div> {
    let emails = known(id, contacts).map(|known| known.emails.as_slice()).filter(|emails| !emails.is_empty())?;
    let lines = emails.iter().enumerate().map(|(index, way)| {
        let address = way.value.clone();
        let remove = Button::icon_only(("remove-own", index), Icon::Close, "Remove").on_click(move |_, _, cx| {
            let nobody = Introduce { address: Some(address.clone()), who: None, relation: None };
            let session = Account::session(cx);
            let answer = online(cx, async move { session.introduce(&nobody).await });
            cx.spawn(async move |cx| {
                if let Err(error) = answer.await {
                    cx.update(|cx| did_not_work("The address wasn't removed.", &error, cx));
                }
            })
            .detach();
        });
        line(("own-way", index), Kind::Email, name, "Email, only you see this".into(), &way.value, cx).child(remove)
    });
    Some(div().flex().flex_col().gap(px(2.)).children(lines))
}

/// Says what somebody is to whoever looks, or asks for it.
pub fn relation_button(id: Uuid, name: SharedString, contacts: &Contacts) -> Button {
    let now = known(id, contacts).map(|known| known.relation.clone()).unwrap_or_default();
    let words = if now.is_empty() { "Add relation" } else { "Edit relation" };
    Button::new("relation", words)
        .icon(Icon::Named("people"))
        .on_click(move |_, window, cx| ask_relation(id, name.clone(), &now, window, cx))
}

/// Whose they are.
pub enum Whose {
    /// Somebody outside the home, who may be new.
    Contact(Contact),
    /// Somebody who lives here.
    Person { id: Uuid, name: SharedString, ways: Ways },
}

/// What only contacts have.
struct About {
    contact: Contact,
    name: Entity<InputState>,
    words: Entity<TextareaState>,
    born: Entity<InputState>,
}

struct Line {
    kind: Kind,
    label: Entity<InputState>,
    value: Entity<InputState>,
}

/// The window in which people write down how to reach somebody.
pub struct Form {
    id: Uuid,
    about: Option<About>,
    lines: Vec<Line>,
    busy: bool,
    trouble: Option<SharedString>,
}

/// Opens it. For a new contact it has an empty name.
/// Somebody who is not among the contacts yet, but whose card somebody has got.
pub fn add_from_card(contact: Contact, window: &mut Window, cx: &mut App) {
    let key = format!("contact:{}", contact.id);
    let make = move |window: &mut Window, cx: &mut App| cx.new(|cx| Form::new(Whose::Contact(contact), window, cx));
    open_one_beside(key, "Add contact", px(480.), make, window, cx);
}

pub fn edit(whose: Whose, window: &mut Window, cx: &mut App) {
    let (key, title) = match &whose {
        Whose::Contact(contact) if contact.name.is_empty() => ("new".to_owned(), "Add contact".to_owned()),
        Whose::Contact(contact) => (contact.id.to_string(), "Edit contact".to_owned()),
        Whose::Person { id, name, .. } => (id.to_string(), format!("Contact details of {name}")),
    };
    let make = move |window: &mut Window, cx: &mut App| cx.new(|cx| Form::new(whose, window, cx));
    open_one_beside(format!("contact:{key}"), title, px(480.), make, window, cx);
}

impl Form {
    fn new(whose: Whose, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (id, ways, contact) = match whose {
            Whose::Contact(contact) => (contact.id, contact.ways.clone(), Some(contact)),
            Whose::Person { id, ways, .. } => (id, ways, None),
        };
        let about = contact.map(|contact| {
            let line = |text: String, example: &'static str, window: &mut Window, cx: &mut Context<Self>| {
                let field = cx.new(|cx| InputState::new(window, cx).placeholder(example).default_value(text));
                Self::listen(&field, window, cx);
                field
            };
            let born = contact.birthday.map(|day| day.strftime("%-d %B %Y").to_string());
            About {
                name: line(contact.name.clone(), "Nora Hill", window, cx),
                words: cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .placeholder("Such as “Leo's dentist, closed on Fridays”")
                        .default_value(contact.about.clone())
                }),
                born: line(born.unwrap_or_default(), A_DAY, window, cx),
                contact,
            }
        });
        let mut this = Self { id, about, lines: Vec::new(), busy: false, trouble: None };
        for kind in Kind::ALL {
            for way in kind.of(&ways) {
                this.add(kind, way.clone(), window, cx);
            }
        }
        // What nearly everybody has.
        for kind in [Kind::Phone, Kind::Email] {
            if ways.is_empty() {
                this.add(kind, Way::default(), window, cx);
            }
        }
        let first = this.about.as_ref().map(|about| &about.name).or(this.lines.first().map(|line| &line.value));
        if let Some(first) = first.cloned() {
            window.defer(cx, move |window, cx| first.update(cx, |field, cx| field.focus(window, cx)));
        }
        this
    }

    fn listen(field: &Entity<InputState>, window: &mut Window, cx: &mut Context<Self>) {
        cx.subscribe_in(field, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.save(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        })
        .detach();
    }

    fn add(&mut self, kind: Kind, way: Way, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        let [label, value] = [("Label", way.label), (kind.example(), way.value)].map(|(example, text)| {
            let field = cx.new(|cx| InputState::new(window, cx).placeholder(example).default_value(text));
            Self::listen(&field, window, cx);
            field
        });
        self.lines.push(Line { kind, label, value: value.clone() });
        value
    }

    fn ways(&self, cx: &App) -> Ways {
        let mut ways = Ways::default();
        for line in &self.lines {
            let text = |field: &Entity<InputState>| field.read(cx).value().to_string();
            line.kind.of_mut(&mut ways).push(Way { label: text(&line.label), value: text(&line.value) });
        }
        ways.clean()
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let (session, ways, id) = (Account::session(cx), self.ways(cx), self.id);
        let answer = match &self.about {
            None => online(cx, async move { session.save_ways(id, &ways).await.map(|()| true) }),
            Some(about) => {
                let Ok(name) = clean_name(&about.name.read(cx).value()) else { return };
                let born = about.born.read(cx).value().trim().to_owned();
                let words = about.words.read(cx).value().trim().to_owned();
                let contact = Contact { name, about: words, ways, ..about.contact.clone() };
                online(cx, save(session, contact, born))
            }
        };
        (self.busy, self.trouble) = (true, None);
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match answer {
                    Ok(true) => close_dialog(window, cx),
                    Ok(false) => this.trouble = Some(NO_DAY.into()),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn line(&self, index: usize, line: &Line, cx: &mut Context<Self>) -> Div {
        let remove = cx.listener(move |this, _: &gpui_kit::ClickEvent, _, cx| {
            this.lines.remove(index);
            cx.notify();
        });
        let name = line.kind.name();
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(line.kind.icon().size(px(18.)).text_color(cx.style().colors.text_secondary))
            .child(div().flex_1().min_w_0().child(Field::new(&line.value, name).bare().disabled(self.busy)))
            .child(div().w(px(110.)).child(Field::new(&line.label, format!("Label of {name}")).bare()))
            .child(Button::icon_only(("remove", index), Icon::Close, "Remove").on_click(remove))
    }

    /// Who somebody outside the home is.
    fn who(&self, about: &About) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(Field::new(&about.name, "Name").icon(Icon::Person).disabled(self.busy))
            .child(LongField::new(&about.words, "Description (optional)").height(px(48.)))
    }

    /// When they were born, and who sees all of it.
    fn more(&self, about: &About, cx: &mut Context<Self>) -> Div {
        let choose = cx.listener(|this, audience: &Audience, _, cx| {
            if let Some(about) = &mut this.about {
                about.contact.audience = *audience;
            }
            cx.notify();
        });
        let choose = move |audience, window: &mut Window, cx: &mut App| choose(&audience, window, cx);
        // For one that is there already, that has a place of its own.
        let is_new = about.contact.name.is_empty();
        let whose = is_new.then(|| div().flex().child(visible_to("audience", about.contact.audience, cx, choose)));
        let born = Field::new(&about.born, "Birthday (optional)").disabled(self.busy);
        div().flex().flex_col().gap(px(12.)).child(born.hint("Shown in the Birthdays calendar")).children(whose)
    }
}

/// Whether the birthday is one. Nothing is saved otherwise.
async fn save(session: Session, mut contact: Contact, born: String) -> Result<bool, Error> {
    contact.birthday = if born.is_empty() { None } else { read_birthday(&session, born.clone()).await? };
    if contact.birthday.is_none() && !born.is_empty() {
        return Ok(false);
    }
    session.save_contact(&contact).await.map(|()| true)
}

impl Render for Form {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let about = self.about.take();
        let (who, more) =
            (about.as_ref().map(|about| self.who(about)), about.as_ref().map(|about| self.more(about, cx)));
        self.about = about;
        let lines = std::mem::take(&mut self.lines);
        let shown: Vec<_> = lines.iter().enumerate().map(|(index, line)| self.line(index, line, cx)).collect();
        self.lines = lines;
        let this = cx.entity();
        let kinds = Kind::ALL.map(|kind| Picked::from(kind.name()).icon(kind.icon()));
        let trigger = Button::new("add-way", "Add").icon(Icon::Add);
        let add = menu("add-way-menu", trigger, Anchor::TopLeft, kinds.to_vec(), move |index, window, cx| {
            this.update(cx, |this, cx| {
                let field = this.add(Kind::ALL[index], Way::default(), window, cx);
                field.update(cx, |field, cx| field.focus(window, cx));
                cx.notify();
            });
        });
        let has_name = self.about.as_ref().is_none_or(|about| !about.name.read(cx).value().trim().is_empty());
        let save = Button::new("save", "Save")
            .primary()
            .busy(self.busy)
            .needs((!has_name).then_some("Enter a name"))
            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, words));
        let content = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .children(who)
            .child(div().flex().flex_col().gap(px(8.)).children(shown).child(div().flex().child(add)))
            .children(more);
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(dialog_content(content, window, cx))
            .child(smooth("trouble").in_gap(px(12.)).children(trouble))
            .child(dialog_buttons(save, cancel, None, cx))
    }
}

/// How to reach somebody who lives here, as far as that is known.
pub fn of_person(contacts: &Contacts, person: Uuid) -> Ways {
    contacts.people.iter().find(|one| one.person == person).map(|one| one.ways.clone()).unwrap_or_default()
}
