//! Who is behind an address: a small card that says what the hub knows about them, and a place to say who they are.
//!
//! Anybody can write any name into a mail. So a picture, a relation and everything else that the person knows about
//! somebody goes by the address, and the hub says it for each mail, see [`Party::known`].

use std::rc::Rc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, Entity, Focusable, Hsla, Pixels, Role, SharedString, Window, div, px,
};
use hub_app::{
    Account, Entered, HomePeople, Loaded, Relation, did_not_work, failure, on_change, online, words::many, your,
};
use hub_client::protocol::{
    contacts::{CONTACTS, Contacts, Introduce, KNOWN, Known, Whom},
    mail::{AboutAddress, Doubt, MAIL, Mail, Party},
};
use hub_ui::{
    ActiveStyle, Asked, Avatar, Button, Close, Field, Icon, Kind, Notice, Peek, Picked, StyledText, Tone, close_dialog,
    dialog_buttons, menu, open_dialog, region, smooth,
};
use jiff::{Timestamp, tz::TimeZone};
use uuid::Uuid;

/// The picture of whoever has an address. The name alone never brings the picture of somebody at home.
pub fn avatar(party: &Party, size: Pixels) -> Avatar {
    Avatar::new(party.called().to_owned()).of(party.known.as_ref().map(|known| known.id)).size(size)
}

/// The same for whoever looks at it.
pub fn my_avatar(size: Pixels, cx: &App) -> Avatar {
    let me = &cx.global::<Account>().me.person;
    Avatar::new(me.name.clone()).of(me.id).size(size)
}

/// What somebody does from the card that the page around it has to carry out.
pub enum Act {
    Write(Party),
    Find(SharedString),
    Rule(Party),
    Block(Party),
}

type OnAct = Rc<dyn Fn(Act, &mut Window, &mut App)>;

/// What a card is about: somebody in a mail, and what speaks against that mail if they sent it.
#[derive(Clone)]
pub struct Subject {
    pub party: Party,
    pub doubts: Vec<Doubt>,
}

/// Shows the card for somebody when the pointer rests on `trigger`, or with a click.
pub fn peek(
    id: impl Into<gpui_kit::ElementId>,
    subject: Subject,
    trigger: impl IntoElement,
    act: impl Fn(Act, &mut Window, &mut App) + 'static,
) -> Peek {
    let act: OnAct = Rc::new(act);
    let label = format!("About {}", subject.party.called());
    Peek::new(id, label, trigger).card(move |close, window, cx| card(&subject, &act, close, window, cx))
}

/// Shows who a mail came from and went to, with all addresses, and what the service of the mailbox says about it.
pub fn details(id: impl Into<gpui_kit::ElementId>, mail: &Mail, trigger: impl IntoElement) -> Peek {
    let mail = Rc::new(Letterhead {
        from: mail.from.clone(),
        to: mail.to.clone(),
        cc: mail.cc.clone(),
        at: mail.at,
        is_mine: mail.is_mine,
        is_proven: mail.is_proven,
    });
    Peek::new(id, "Email details", trigger).card(move |_, window, cx| letterhead(&mail, window, cx))
}

struct Letterhead {
    from: Party,
    to: Vec<Party>,
    cc: Vec<Party>,
    at: Timestamp,
    is_mine: bool,
    is_proven: Option<bool>,
}

fn letterhead(mail: &Letterhead, window: &mut Window, cx: &mut App) -> AnyElement {
    let style = cx.style();
    let c = style.colors.clone();
    let people = |name: &'static str, all: &[Party], window: &mut Window, cx: &mut App| {
        (!all.is_empty()).then(|| {
            let rows = all.iter().enumerate().map(|(index, party)| {
                let is_named = party.called() != party.address;
                div()
                    .id((name, index))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(avatar(party, px(26.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().text_body(&style).child(party.called().to_owned()))
                            .when(is_named, |this| {
                                this.child(div().truncate().text_caption(&style).child(party.address.clone()))
                            }),
                    )
                    .child(copy(&party.address, true, window, cx))
            });
            let rows: Vec<_> = rows.collect();
            div()
                .flex()
                .items_start()
                .gap(px(10.))
                .child(div().w(px(38.)).flex_none().pt(px(6.)).text_caption(&style).child(name))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(6.)).children(rows))
        })
    };
    let from = people("From", std::slice::from_ref(&mail.from), window, cx);
    let to = people("To", &mail.to, window, cx);
    let cc = people("Cc", &mail.cc, window, cx);
    let line = |icon: Icon, color: Hsla, words: String| {
        div()
            .flex()
            .items_start()
            .gap(px(8.))
            .text_caption(&style)
            .child(icon.size(px(15.)).flex_none().text_color(color))
            .child(div().flex_1().min_w_0().child(words))
    };
    let checked = (!mail.is_mine).then(|| {
        let color = if mail.is_proven == Some(false) { c.critical } else { c.text_tertiary };
        line(Icon::Shield, color, checked(mail.is_proven, &mail.from.address))
    });
    let at = TimeZone::system().to_datetime(mail.at);
    let at = format!("{} at {}", at.strftime("%A %-d %B %Y"), region().time(at.time()));
    div()
        .id("letterhead")
        .w(px(400.))
        .max_h(px(420.))
        .overflow_y_scroll()
        .p(px(14.))
        .flex()
        .flex_col()
        .gap(px(12.))
        .children(from)
        .children(to)
        .children(cc)
        .child(
            div()
                .pt(px(10.))
                .border_t_1()
                .border_color(c.divider)
                .flex()
                .flex_col()
                .gap(px(7.))
                .child(line(Icon::Clock, c.text_tertiary, at))
                .children(checked),
        )
        .into_any_element()
}

/// What the service of the mailbox says about where a mail came from.
fn checked(is_proven: Option<bool>, address: &str) -> String {
    let site = address.rsplit_once('@').map_or(address, |(_, site)| site);
    match is_proven {
        Some(true) => format!("Your email provider confirmed that this was sent from {site}."),
        Some(false) => format!("Your email provider couldn't confirm that this was sent from {site}."),
        None => format!("Your email provider doesn't say whether this was really sent from {site}."),
    }
}

/// What the hub knows about an address, for as long as its card is there.
struct Met {
    about: Loaded<AboutAddress>,
}

impl Met {
    fn new(party: &Party, cx: &mut Context<Self>) -> Self {
        Self::load(party.clone(), cx);
        let party = party.clone();
        on_change(cx, &[MAIL, CONTACTS, KNOWN], move |_, cx| Self::load(party.clone(), cx));
        Self { about: Loaded::Loading }
    }

    fn load(party: Party, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let ask = async move { session.about_mail_address(&party.address, &party.name).await };
        Loaded::fetch(cx, |this: &mut Self| &mut this.about, ask);
    }
}

/// Who somebody is to the person, such as `Your mother · Lives here`.
fn standing(known: &Known, cx: &App) -> String {
    if known.id == cx.global::<Account>().me.person.id {
        return "That's you".into();
    }
    let whence = if known.lives_here { "Lives here" } else { "In your contacts" };
    your(&known.relation).map_or(whence.into(), |relation| format!("{relation} · {whence}"))
}

/// How much there has been with them, such as `24 emails from them, 3 from you, since May 2024`.
fn between(about: &AboutAddress) -> String {
    let AboutAddress { heard, written, .. } = *about;
    let count = |count: u32| many(count as usize, "email", "emails");
    let month = |at: Timestamp| TimeZone::system().to_datetime(at).strftime("%B %Y").to_string();
    let since = || {
        let first = about.first_at.map(month).filter(|first| *first != month(Timestamp::now()));
        first.map(|first| format!(", since {first}")).unwrap_or_default()
    };
    match (heard, written) {
        (0, 0) => "No emails with this address yet".into(),
        (1, 0) => "First email from this address".into(),
        (heard, 0) => format!("{} from them, none from you{}", count(heard), since()),
        (0, written) => format!("{} from you, none from them{}", count(written), since()),
        (heard, written) => format!("{} from them, {written} from you{}", count(heard), since()),
    }
}

fn card(subject: &Subject, act: &OnAct, close: &Close, window: &mut Window, cx: &mut App) -> AnyElement {
    let Subject { party, doubts } = subject;
    let style = cx.style();
    let c = style.colors.clone();
    let key = SharedString::from(format!("met-{}", party.address));
    let met = window.use_keyed_state(key, cx, |_, cx| Met::new(party, cx));
    let about = met.read(cx).about.ready().cloned();
    let is_grave = doubts.iter().any(Doubt::is_grave);
    // The hub says who that is only if nothing speaks against the mail.
    let known = about.as_ref().and_then(|about| about.known.clone()).or(party.known.clone()).filter(|_| !is_grave);
    let shown = Party { known: known.clone(), ..party.clone() };

    let under_name = match (&known, is_grave) {
        (Some(known), _) => standing(known, cx),
        (None, true) => "This email may not be from them".into(),
        (None, false) => "Not in your contacts".into(),
    };
    let head = div().flex().items_center().gap(px(12.)).child(avatar(&shown, px(44.))).child(
        div().flex_1().min_w_0().child(div().text_strong(&style).truncate().child(shown.called().to_owned())).child(
            div()
                .text_caption(&style)
                .when(is_grave, |this| this.text_color(c.critical))
                .child(SharedString::from(under_name)),
        ),
    );

    let line = |icon: Icon, words: SharedString| {
        div()
            .flex()
            .items_start()
            .gap(px(8.))
            .text_caption(&style)
            .child(icon.size(px(15.)).flex_none().text_color(c.text_tertiary))
            .child(div().flex_1().min_w_0().child(words))
    };
    // What they call themselves, where the person calls them something else.
    let calls_themselves = (known.is_some() && !party.name.is_empty() && party.name != shown.called())
        .then(|| line(Icon::People, format!("Calls themselves “{}”", party.name).into()));
    let history = about.as_ref().map(|about| line(Icon::Named("mail"), between(about).into()));
    let blocked = about.as_ref().and_then(|about| about.blocked_by).map(|rule| {
        let unblock = Button::new("unblock", "Unblock").small().on_click(move |_, _, cx| {
            let session = Account::session(cx);
            let answer = online(cx, async move { session.remove_mail_rule(rule).await });
            cx.spawn(async move |cx| {
                if let Err(error) = answer.await {
                    cx.update(|cx| did_not_work("They couldn't be unblocked.", &error, cx));
                }
            })
            .detach();
        });
        line(Icon::Shield, "Blocked. New emails from them go to spam".into()).items_center().child(unblock)
    });
    let is_blocked = blocked.is_some();

    let does = |act: &OnAct, close: &Close, make: fn(Party) -> Act| {
        let (act, close, party) = (act.clone(), close.clone(), shown.clone());
        move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
            close.now(cx);
            act(make(party.clone()), window, cx);
        }
    };
    // Nobody should write to whoever only pretends.
    let blocks = is_grave && !is_blocked;
    let more = {
        let (act, close, party) = (act.clone(), close.clone(), shown.clone());
        let mut options = vec![Picked::from("Create rule").icon(Icon::Named("filter"))];
        if !is_blocked && !blocks {
            options.push(Picked::from("Block").icon(Icon::Shield));
        }
        let trigger = Button::icon_only("sender-more", Icon::More, "More");
        menu("sender-menu", trigger, gpui_kit::Anchor::TopLeft, options, move |index, window, cx| {
            close.now(cx);
            let what = if index == 0 { Act::Rule(party.clone()) } else { Act::Block(party.clone()) };
            act(what, window, cx);
        })
    };
    let write = (!is_grave).then(|| {
        let write = Button::new("sender-write", "Write email").icon(Icon::Named("compose"));
        write.on_click(does(act, close, Act::Write))
    });
    let block = blocks.then(|| {
        let block = Button::new("sender-block", "Block").icon(Icon::Shield);
        block.on_click(does(act, close, Act::Block))
    });
    let find = Button::new("sender-find", "Show emails").icon(Icon::Search);
    let deeds = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .children(write)
        .children(block)
        .child(find.on_click(does(act, close, |party| Act::Find(all_with(&party)))))
        .child(more);

    div()
        .w(px(330.))
        .p(px(14.))
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(head)
        .child(address(&party.address, window, cx))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(7.))
                // Room for it from the beginning, so that the buttons don't move under the pointer.
                .min_h(style.metrics.caption.line)
                .children(history)
                .children(calls_themselves)
                .children(blocked),
        )
        .child(deeds)
        .children(who_is_it(&shown, about.as_ref(), doubts, close, cx))
        .into_any_element()
}

/// A search for everything from and to them.
fn all_with(party: &Party) -> SharedString {
    match &party.known {
        Some(known) => format!("with:\"{}\"", known.name).into(),
        None => format!("with:{}", party.address).into(),
    }
}

/// Copies an address, and says so.
fn copy(address: &str, is_small: bool, window: &mut Window, cx: &mut App) -> Button {
    let key = SharedString::from(format!("copied-{address}"));
    let copied = window.use_keyed_state(key, cx, |_, _| false);
    let (icon, name) = match *copied.read(cx) {
        true => (Icon::Check, "Copied"),
        false => (Icon::Copy, if is_small { "Copy address" } else { "Copy" }),
    };
    let button = match is_small {
        true => Button::icon_only("copy-address", icon, name),
        false => Button::new("copy-address", name).icon(icon).kind(Kind::Subtle),
    };
    let text = address.to_owned();
    button.small().on_click(move |_, _, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        copied.update(cx, |copied, cx| {
            *copied = true;
            cx.notify();
        });
    })
}

/// The address, which can always be copied.
fn address(address: &str, window: &mut Window, cx: &mut App) -> AnyElement {
    let style = cx.style();
    let c = style.colors.clone();
    let copy = copy(address, false, window, cx);
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .pl(px(12.))
        .pr(px(4.))
        .py(px(3.))
        .rounded(style.metrics.control_radius)
        .bg(c.subtle_hover)
        // All of it, because its end says where it comes from.
        .child(div().flex_1().min_w_0().text_body(&style).child(address.to_owned()))
        .child(copy)
        .into_any_element()
}

/// The place where somebody says who it is. The hub may ask whether it is somebody they know, and never decides that.
fn who_is_it(
    party: &Party,
    about: Option<&AboutAddress>,
    doubts: &[Doubt],
    close: &Close,
    cx: &App,
) -> Option<AnyElement> {
    let about = about?;
    let style = cx.style();
    let c = &style.colors;
    let caption = |words: SharedString| div().flex_1().min_w_0().text_caption(&style).child(words);
    let say = |label: &'static str, may_be: Option<Known>| {
        let (close, party) = (close.clone(), party.clone());
        Button::new("who", label).small().on_click(move |_, window, cx| {
            close.now(cx);
            WhoForm::open(party.clone(), may_be.clone(), window, cx);
        })
    };
    let below = div().flex().items_center().gap(px(10.)).pt(px(10.)).border_t_1().border_color(c.divider);
    // Whoever only pretends must not become somebody the person knows.
    if doubts.iter().any(Doubt::is_grave) {
        let words = "If you're sure who it is, mark the email as safe first. Then you can say who this is here.";
        return Some(below.child(caption(words.into())).into_any_element());
    }
    let known_elsewhere = doubts.iter().find_map(|doubt| match doubt {
        Doubt::NewAddress { known } => Some(known.clone()),
        _ => None,
    });
    let row = match (&party.known, &about.may_be, known_elsewhere) {
        (Some(_), ..) => below.child(caption("Only you see who this is to you.".into())).child(say("Change", None)),
        (None, _, Some(known)) => {
            let words = format!("Someone with this name usually writes from {known}. Is this address theirs too?");
            below.child(caption(words.into())).child(say("This is…", None))
        }
        (None, Some(may_be), None) => {
            let words = format!("Is this {}?", may_be.name);
            below.child(caption(words.into())).child(say("Yes…", Some(may_be.clone()))).child(say("No…", None))
        }
        (None, None, None) => {
            let words = "Tell the hub who this is, and your assistant knows too.";
            below.child(caption(words.into())).child(say("This is…", None))
        }
    };
    Some(row.into_any_element())
}

/// Somebody to choose from.
#[derive(Clone)]
struct Candidate {
    id: Uuid,
    name: SharedString,
    note: SharedString,
    relation: String,
}

/// Asks who has an address, and what they are to the person.
struct WhoForm {
    party: Party,
    name: Entity<InputState>,
    relation: Entity<Relation>,
    contacts: Loaded<Contacts>,
    /// Somebody the hub knows, or somebody new with the name that stands there.
    chosen: Option<Uuid>,
    /// It writes a name itself at this moment.
    is_filling: bool,
    busy: bool,
    trouble: Option<SharedString>,
}

impl WhoForm {
    fn open(party: Party, may_be: Option<Known>, window: &mut Window, cx: &mut App) {
        let make = move |window: &mut Window, cx: &mut App| {
            let form = cx.new(|cx| Self::new(party, may_be, window, cx));
            let name = form.read(cx).name.clone();
            // Whoever is called something else than in the mail can type that right away.
            name.update(cx, |name, cx| name.select_all(window, cx));
            let focus = name.focus_handle(cx);
            Asked::focused(form, focus)
        };
        open_dialog("Who is this?", px(480.), make, window, cx);
    }

    fn new(party: Party, may_be: Option<Known>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let known = party.known.clone().or(may_be);
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Name"));
        let relation = known.as_ref().map(|known| known.relation.clone()).unwrap_or_default();
        let relation = cx.new(|cx| Relation::new(&relation, window, cx));
        let first = known.as_ref().map_or(party.name.clone(), |known| known.name.clone());
        name.update(cx, |state, cx| state.set_value(first, window, cx));
        cx.subscribe_in(&name, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change if !std::mem::take(&mut this.is_filling) => {
                // Whoever types another name means somebody else.
                this.chosen = None;
                this.trouble = None;
                cx.notify();
            }
            InputEvent::PressEnter { .. } => this.save(window, cx),
            _ => {}
        })
        .detach();
        cx.subscribe_in(&relation, window, |this, _, _: &Entered, window, cx| this.save(window, cx)).detach();
        let session = Account::session(cx);
        Loaded::fetch(cx, |this: &mut Self| &mut this.contacts, async move { session.contacts().await });
        Self {
            party,
            name,
            relation,
            contacts: Loaded::Loading,
            chosen: known.map(|known| known.id),
            is_filling: false,
            busy: false,
            trouble: None,
        }
    }

    fn all(&self, cx: &App) -> Vec<Candidate> {
        let contacts = self.contacts.ready();
        let relation = |id: Uuid| {
            let known = contacts.and_then(|all| all.known.iter().find(|known| known.id == id));
            known.map(|known| known.relation.clone()).unwrap_or_default()
        };
        let at_home = HomePeople::all(cx).iter().map(|person| Candidate {
            id: person.id,
            name: person.name.clone().into(),
            note: "Lives here".into(),
            relation: relation(person.id),
        });
        let others = contacts.into_iter().flat_map(|all| &all.contacts).map(|contact| {
            let email = contact.ways.emails.first().map(|way| way.value.clone());
            Candidate {
                id: contact.id,
                name: contact.name.clone().into(),
                note: email.unwrap_or_else(|| "In your contacts".into()).into(),
                relation: relation(contact.id),
            }
        });
        at_home.chain(others).collect()
    }

    /// Those whom somebody may mean, the chosen one first.
    fn offers(&self, cx: &App) -> Vec<Candidate> {
        const MOST: usize = 4;
        let typed = self.name.read(cx).value().trim().to_lowercase();
        let mut all = self.all(cx);
        all.retain(|one| Some(one.id) == self.chosen || typed.is_empty() || fits(&one.name.to_lowercase(), &typed));
        all.sort_by_key(|one| (Some(one.id) != self.chosen, one.name.to_lowercase() != typed));
        all.truncate(MOST);
        all
    }

    fn choose(&mut self, one: Candidate, window: &mut Window, cx: &mut Context<Self>) {
        self.chosen = Some(one.id);
        if self.name.read(cx).value() != one.name {
            self.is_filling = true;
            self.name.update(cx, |state, cx| state.set_value(one.name.clone(), window, cx));
        }
        if !one.relation.is_empty() {
            self.relation.update(cx, |field, cx| field.set(&one.relation, window, cx));
        }
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        if self.busy || name.is_empty() {
            return;
        }
        let who = match self.chosen {
            Some(id) => Whom::Known(id),
            None => Whom::New { id: Uuid::now_v7(), name },
        };
        let (address, relation) = (Some(self.party.address.clone()), Some(self.relation.read(cx).value(cx)));
        self.tell(Introduce { address, who: Some(who), relation }, window, cx);
    }

    fn tell(&mut self, said: Introduce, window: &mut Window, cx: &mut Context<Self>) {
        (self.busy, self.trouble) = (true, None);
        let session = Account::session(cx);
        let answer = online(cx, async move { session.introduce(&said).await });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match answer {
                    Ok(_) => close_dialog(window, cx),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn offer(&self, index: usize, one: &Candidate, cx: &mut Context<Self>) -> AnyElement {
        let picked = one.clone();
        let note = your(&one.relation).map_or(one.note.clone(), |relation| format!("{relation} · {}", one.note).into());
        let face = Avatar::new(one.name.clone()).of(one.id).size(px(30.));
        let choose =
            cx.listener(move |this, _: &gpui_kit::ClickEvent, window, cx| this.choose(picked.clone(), window, cx));
        self.row(index, face.into_any_element(), one.name.clone(), note, self.chosen == Some(one.id), cx)
            .on_click(choose)
            .into_any_element()
    }

    fn row(
        &self,
        index: usize,
        face: AnyElement,
        name: SharedString,
        note: SharedString,
        is_chosen: bool,
        cx: &App,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let style = cx.style();
        let c = &style.colors;
        div()
            .id(("who-may", index))
            .role(Role::RadioButton)
            .aria_label(format!("{name}. {note}"))
            .aria_selected(is_chosen)
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(10.))
            .py(px(7.))
            .rounded(style.metrics.control_radius)
            .when(is_chosen, |this| this.bg(c.subtle_hover))
            .hover(|this| this.bg(c.subtle_hover))
            .child(face)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().text_body(&style).child(name))
                    .child(div().truncate().text_caption(&style).child(note)),
            )
            .when(is_chosen, |this| this.child(Icon::Check.size(px(17.)).flex_none().text_color(c.accent_text)))
    }
}

/// Whether a name has a word that begins like this.
fn fits(name: &str, typed: &str) -> bool {
    name.starts_with(typed) || name.split_whitespace().any(|word| word.starts_with(typed))
}

impl Render for WhoForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = style.colors.clone();
        let typed: SharedString = self.name.read(cx).value().trim().to_owned().into();
        let offers = self.offers(cx);
        let mut rows: Vec<AnyElement> =
            offers.iter().enumerate().map(|(index, one)| self.offer(index, one, cx)).collect();
        if !typed.is_empty() {
            let plus = div()
                .size(px(30.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(c.subtle_pressed)
                .child(Icon::Add.size(px(16.)));
            let words = format!("Add “{typed}” as a new contact");
            let row = self.row(
                rows.len(),
                plus.into_any_element(),
                words.into(),
                "Only you see them".into(),
                self.chosen.is_none(),
                cx,
            );
            let new = row.on_click(cx.listener(|this, _, _, cx| {
                this.chosen = None;
                cx.notify();
            }));
            rows.push(new.into_any_element());
        }
        let title = div().flex().items_center().gap(px(12.)).child(avatar(&self.party, px(40.))).child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().truncate().text_strong(&style).child(match self.party.name.is_empty() {
                    true => self.party.called().to_owned(),
                    false => self.party.name.clone(),
                }))
                .child(div().truncate().text_caption(&style).child(self.party.address.clone())),
        );
        let why = "The hub then says who it is wherever they write to you. Your assistant knows it when it sorts, searches \
                   and summarizes your mail, so “emails from my mother” finds them. No one else at home sees this.";
        let forget = self.party.known.is_some().then(|| {
            let address = self.party.address.clone();
            Button::new("not-them", "This isn't them")
                .kind(Kind::Subtle)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let nobody = Introduce { address: Some(address.clone()), who: None, relation: None };
                    this.tell(nobody, window, cx);
                }))
                .into_any_element()
        });
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, words));
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(title)
            .child(Field::new(&self.name, "Name"))
            .child(div().flex().flex_col().gap(px(2.)).mt(px(-8.)).children(rows))
            .child(self.relation.clone())
            .child(div().text_caption(&style).child(why))
            .child(smooth("trouble").in_gap(px(16.)).children(trouble))
            .child(dialog_buttons(
                Button::new("save-who", "Save")
                    .primary()
                    .busy(self.busy)
                    .needs(typed.is_empty().then_some("Enter a name"))
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                Button::new("no-who", "Cancel").on_click(|_, window, cx| close_dialog(window, cx)),
                forget,
                cx,
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_says_how_much_there_has_been() {
        let about = |heard, written| AboutAddress {
            heard,
            written,
            first_at: Some("2024-05-03T12:00:00Z".parse().unwrap()),
            ..AboutAddress::default()
        };
        assert_eq!(between(&AboutAddress::default()), "No emails with this address yet");
        assert_eq!(between(&about(1, 0)), "First email from this address");
        assert_eq!(between(&about(24, 3)), "24 emails from them, 3 from you, since May 2024");
        assert_eq!(between(&about(2, 0)), "2 emails from them, none from you, since May 2024");
        assert_eq!(between(&about(0, 1)), "1 email from you, none from them, since May 2024");
    }

    #[test]
    fn a_search_finds_all_addresses_of_somebody() {
        let party = Party::new("Rose Berg", "rose@bergs.example");
        assert_eq!(all_with(&party), "with:rose@bergs.example");
        let known =
            Known { id: Uuid::nil(), name: "Mormor Rose".into(), relation: "grandmother".into(), lives_here: false };
        assert_eq!(all_with(&Party { known: Some(known), ..party }), "with:\"Mormor Rose\"");
        assert!(fits("mormor rose", "ro") && !fits("mormor rose", "os"));
    }
}
