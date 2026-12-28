//! How to reach somebody: what is known, to use it with a click, and the small window where people write it down.

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, ClickEvent, ClipboardItem, Context, Div, Entity, Pixels, SharedString, Window, div, px};
use hub_app::{Account, Loaded, ask_relation, did_not_work, failure, online, visible_to};
use hub_client::{
    Error, Session,
    protocol::{
        Audience, clean_name,
        contacts::{CONTACTS, Contact, Contacts, Introduce, Is, KNOWN, Way, Ways},
        mail::Party,
    },
};
use hub_files_ui::choose_photo;
use hub_mail_ui::write_mail_to;
use hub_map_ui::{Wish, show_on_map};
use hub_ui::{
    ActiveStyle, Avatar, Button, Changeable, Choice, Face, Field, FormGroup, Icon, Link, LongField, Notice,
    ORGANIZATION, Picked, Reachable, StyledText, Tone, close_dialog, dialog_buttons, dialog_content, form_block,
    form_clickable, menu, open_one_beside, smooth,
};
use hub_views::people::known_as;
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

/// Stands where nobody has added anything.
pub fn none_yet(cx: &App) -> Div {
    let style = cx.style();
    let words = div().text_body(&style).text_color(style.colors.text_secondary);
    form_block().child(words.child("No phone number or email yet."))
}

/// One row of a group for each. A click uses it, and a button beside it copies it.
pub fn lines(name: &str, ways: &Ways, cx: &App) -> Vec<Div> {
    let all = Kind::ALL.into_iter().flat_map(|kind| kind.of(ways).iter().map(move |way| (kind, way)));
    let lines = all.enumerate().map(|(index, (kind, way))| {
        let label = if way.label.is_empty() { kind.name().to_owned() } else { way.label.clone() };
        form_clickable(line(("way", index), kind, name, label, &way.value, cx))
    });
    lines.collect()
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
                .px(px(10.))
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

/// The addresses that whoever looks has said in Mail are theirs. Nobody else sees those.
pub fn own_lines(id: Uuid, name: &str, contacts: &Contacts, cx: &App) -> Vec<Div> {
    let emails = known_as(id, contacts).map(|known| known.emails.as_slice()).unwrap_or_default();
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
        let label = "Email, only you see this".into();
        form_clickable(line(("own-way", index), Kind::Email, name, label, &way.value, cx).child(remove))
    });
    lines.collect()
}

/// Says what somebody is to whoever looks, or asks for it.
pub fn relation_link(id: Uuid, name: SharedString, contacts: &Contacts) -> Link {
    let now = known_as(id, contacts).map(|known| known.relation.clone()).unwrap_or_default();
    let words = if now.is_empty() { "Add relation" } else { "Edit relation" };
    Link::new("relation", words, move |_, window, cx| ask_relation(id, name.clone(), &now, window, cx))
}

/// Whose they are.
pub enum Whose {
    /// Somebody outside the home or an organization, who may be new.
    Contact(Contact),
    /// Somebody who lives here.
    Person { id: Uuid, name: SharedString, ways: Ways },
}

/// What only those have who don't live here.
struct About {
    contact: Contact,
    /// Whether nobody has saved them yet.
    is_new: bool,
    /// The one that they get, if somebody has chosen one while adding them. The others have a page for that.
    picture: Option<(Vec<u8>, Face)>,
    name: Entity<InputState>,
    words: Entity<TextareaState>,
    born: Entity<InputState>,
    hours: Entity<TextareaState>,
}

struct Line {
    kind: Kind,
    label: Entity<InputState>,
    value: Entity<InputState>,
}

/// What a click on a picture does.
pub const ADD_PICTURE: &str = "Add picture";
pub const CHANGE_PICTURE: &str = "Change picture";
const PICTURE: Pixels = px(76.);

/// The window in which people write down how to reach somebody.
pub struct Form {
    id: Uuid,
    about: Option<About>,
    lines: Vec<Line>,
    busy: bool,
    trouble: Option<SharedString>,
}

/// Somebody whom the hub doesn't know yet, but whose card somebody has got.
pub fn add_from_card(contact: Contact, window: &mut Window, cx: &mut App) {
    open(format!("contact:{}", contact.id), add_words(contact.is), Whose::Contact(contact), true, window, cx);
}

/// Opens the window. Somebody new has an empty name.
pub fn edit(whose: Whose, window: &mut Window, cx: &mut App) {
    let is_new = matches!(&whose, Whose::Contact(contact) if contact.name.is_empty());
    let (key, title) = match &whose {
        Whose::Contact(contact) if is_new => (format!("new:{}", contact.is.kind()), add_words(contact.is).to_owned()),
        Whose::Contact(contact) => (contact.id.to_string(), format!("Edit {}", contact.is.kind())),
        Whose::Person { id, name, .. } => (id.to_string(), format!("Contact details of {name}")),
    };
    open(format!("contact:{key}"), title, whose, is_new, window, cx);
}

fn open(key: String, title: impl Into<SharedString>, whose: Whose, is_new: bool, window: &mut Window, cx: &mut App) {
    let make = move |window: &mut Window, cx: &mut App| cx.new(|cx| Form::new(whose, is_new, window, cx));
    open_one_beside(key, title, px(480.), make, window, cx);
}

/// What the button for a new one says, and the window that it opens.
pub fn add_words(is: Is) -> &'static str {
    match is {
        Is::Person => "Add person",
        Is::Organization => "Add organization",
    }
}

impl Form {
    fn new(whose: Whose, is_new: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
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
                name: line(contact.name.clone(), "Add name", window, cx),
                words: cx.new(|cx| {
                    let example = match contact.is {
                        Is::Person => "Such as “Leo's coach” or “lives next door”",
                        Is::Organization => "Such as Leo's dentist",
                    };
                    TextareaState::new(window, cx).placeholder(example).default_value(contact.about.clone())
                }),
                born: line(born.unwrap_or_default(), A_DAY, window, cx),
                hours: cx.new(|cx| {
                    let hours = TextareaState::new(window, cx).placeholder("Mon–Fri 08:00–16:00");
                    hours.default_value(contact.hours.clone())
                }),
                is_new,
                picture: None,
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
        let usual: &[Kind] = match this.is() {
            Is::Person => &[Kind::Phone, Kind::Email],
            Is::Organization => &Kind::ALL,
        };
        for &kind in usual {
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

    fn is(&self) -> Is {
        self.about.as_ref().map_or(Is::Person, |about| about.contact.is)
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
                let born = match about.contact.is {
                    Is::Person => about.born.read(cx).value().trim().to_owned(),
                    Is::Organization => String::new(),
                };
                let text = |field: &Entity<TextareaState>| field.read(cx).value().trim().to_owned();
                let (words, hours) = (text(&about.words), text(&about.hours));
                let contact = Contact { name, about: words, hours, ways, ..about.contact.clone() };
                let picture = about.picture.as_ref().map(|(jpeg, _)| jpeg.clone());
                online(cx, save(session, contact.clean(), born, picture))
            }
        };
        (self.busy, self.trouble) = (true, None);
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match answer {
                    Ok(true) => {
                        close_dialog(window, cx);
                        // Whoever is new is there to see, wherever somebody added them.
                        if this.about.as_ref().is_some_and(|about| about.is_new) {
                            super::show_outside(this.id, cx);
                        }
                    }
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
            .pl(px(14.))
            .pr(px(8.))
            .child(line.kind.icon().size(px(18.)).text_color(cx.style().colors.text_secondary))
            .child(div().flex_1().min_w_0().child(Field::new(&line.value, name).bare().disabled(self.busy)))
            .child(div().w(px(130.)).child(Field::new(&line.label, format!("Label of {name}")).bare()))
            .child(Button::icon_only(("remove", index), Icon::Close, "Remove").on_click(remove))
    }

    /// Who they are, with a place for a picture beside the name of somebody new.
    fn who(&self, about: &About, cx: &mut Context<Self>) -> Div {
        let who = FormGroup::new()
            .child(Field::new(&about.name, "Name").disabled(self.busy))
            .child(LongField::new(&about.words, "Description (optional)").height(px(48.)));
        let row = div().flex().items_center().gap(px(16.));
        row.children(about.is_new.then(|| Self::picture(about, cx))).child(div().flex_1().min_w_0().child(who))
    }

    /// The picture that somebody new gets.
    fn picture(about: &About, cx: &mut Context<Self>) -> Changeable {
        let name = SharedString::from(about.name.read(cx).value().trim().to_owned());
        let round = if about.contact.is == Is::Organization { ORGANIZATION } else { 0.5 };
        let face = about.picture.as_ref().map(|(_, face)| face.clone());
        let draw = move |size: Pixels| {
            let avatar = Avatar::new(name.clone()).size(size).round(round);
            if let Some(face) = face.clone() { avatar.showing(face) } else { avatar }
        };
        let words = if about.picture.is_some() { CHANGE_PICTURE } else { ADD_PICTURE };
        let (shown, this) = (draw(PICTURE), cx.weak_entity());
        let choose = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            let (draw, this) = (draw.clone(), this.clone());
            let take = move |jpeg: Vec<u8>, cx: &mut App| match Face::new(&jpeg) {
                Ok(face) => {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(about) = &mut this.about {
                            about.picture = Some((jpeg, face));
                        }
                        cx.notify();
                    });
                }
                Err(error) => tracing::warn!(%error, "a photo that was just made cannot be read"),
            };
            let now = move |size: Pixels, _: &App| draw(size).into_any_element();
            choose_photo(words, round, now, take, window, cx);
        };
        Changeable::new("picture", words, shown, choose).round(round)
    }

    /// When they were born or when they are open, and who sees all of it.
    fn more(&self, about: &About, cx: &mut Context<Self>) -> FormGroup {
        let choose = cx.listener(|this, audience: &Audience, _, cx| {
            if let Some(about) = &mut this.about {
                about.contact.audience = *audience;
            }
            cx.notify();
        });
        let choose = move |audience, window: &mut Window, cx: &mut App| choose(&audience, window, cx);
        let is = about.contact.is;
        let only = match is {
            Is::Person => {
                let born = Field::new(&about.born, "Birthday (optional)").disabled(self.busy);
                born.hint("Shown in the Birthdays calendar").into_any_element()
            }
            Is::Organization => {
                LongField::new(&about.hours, "Opening hours (optional)").height(px(48.)).into_any_element()
            }
        };
        let last = match about.is_new {
            true => visible_to("audience", about.contact.audience, cx, choose),
            // For one that is there already, that has a place of its own. But a file or the assistant can have taken a
            // company for a person.
            false => {
                let this = cx.weak_entity();
                let kinds = [Is::Person, Is::Organization];
                let options = ["Person", "Organization"].map(Picked::from).to_vec();
                let now = kinds.iter().position(|one| *one == is);
                Choice::new("kind", options, now).label("Kind").on_pick(move |index, _, cx| {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(about) = &mut this.about {
                            about.contact.is = kinds[index];
                        }
                        cx.notify();
                    });
                })
            }
        };
        FormGroup::new().child(only).child(last)
    }
}

/// Whether the birthday is one. Nothing is saved otherwise.
async fn save(session: Session, mut contact: Contact, born: String, picture: Option<Vec<u8>>) -> Result<bool, Error> {
    contact.birthday = if born.is_empty() { None } else { session.read_birthday(born.clone()).await? };
    if contact.birthday.is_none() && !born.is_empty() {
        return Ok(false);
    }
    session.save_contact(&contact).await?;
    if let Some(picture) = picture {
        session.choose_contact_picture(contact.id, picture).await?;
    }
    Ok(true)
}

impl Render for Form {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let about = self.about.take();
        let (who, more) =
            (about.as_ref().map(|about| self.who(about, cx)), about.as_ref().map(|about| self.more(about, cx)));
        self.about = about;
        let lines = std::mem::take(&mut self.lines);
        let shown = lines.iter().enumerate();
        let shown = shown.map(|(index, line)| (("way", line.value.entity_id()), self.line(index, line, cx)));
        let shown: Vec<_> = shown.collect();
        self.lines = lines;
        let this = cx.entity();
        let kinds = Kind::ALL.map(|kind| Picked::from(kind.name()).icon(kind.icon()));
        let trigger = Button::new("add-way", "Add").icon(Icon::Add).kind(hub_ui::Kind::Subtle).small();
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
            .child(FormGroup::new().in_order("ways", shown).child(form_block().flex().py(px(6.)).pl(px(4.)).child(add)))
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
