//! Who belongs to which organization: the people that a family knows at a school, and the school on the page of a child.

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, ClickEvent, Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, AddWho, HomePeople, WhoPicked, ask_hub, did_not_work, gone, online};
use hub_client::protocol::contacts::{Contact, Contacts, Is};
use hub_ui::{
    ActiveStyle, AskName, Avatar, Button, FORM_PICTURE, FormGroup, FormOption, Icon, Kind, ORGANIZATION, Picked,
    StyledText, form_block, menu,
};
use uuid::Uuid;

use super::{show_outside, show_person};

/// The people of an organization, or the organizations of somebody.
pub struct Belonging {
    whose: Uuid,
    pub is: Is,
    add: Entity<AddWho>,
    /// Who is there already, to leave them out when somebody adds another one.
    there: Vec<Uuid>,
}

/// The other side of it: somebody, or an organization.
struct Other {
    id: Uuid,
    name: SharedString,
    role: SharedString,
}

impl Belonging {
    /// `is` says what `whose` is.
    pub fn new(whose: Uuid, is: Is, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let this = cx.weak_entity();
        let there = move |cx: &App| this.upgrade().map(|this| this.read(cx).there.clone()).unwrap_or_default();
        let (words, others) = match is {
            Is::Organization => ("Add person", Is::Person),
            Is::Person => ("Add organization", Is::Organization),
        };
        let button = move || Button::new("add-belonging", words).icon(Icon::Add).kind(Kind::Subtle).small();
        let add = cx.new(|cx| AddWho::new(button, Anchor::BottomRight, there, window, cx).only(others, window, cx));
        cx.subscribe(&add, |this, _, WhoPicked(known), cx| {
            let (organization, person) = this.pair(known.id);
            say(organization, person, String::new(), cx);
        })
        .detach();
        Self { whose, is, add, there: Vec::new() }
    }

    /// The organization and the person.
    fn pair(&self, other: Uuid) -> (Uuid, Uuid) {
        match self.is {
            Is::Organization => (self.whose, other),
            Is::Person => (other, self.whose),
        }
    }

    /// Everybody on the other side, those at home first.
    fn others(&self, contacts: &Contacts, cx: &App) -> Vec<Other> {
        let known = |id: Uuid| contacts.contacts.iter().find(|contact| contact.id == id);
        let name = |id: Uuid| {
            let at_home = HomePeople::name(id, cx).map(str::to_owned);
            at_home.or_else(|| known(id).map(|contact: &Contact| contact.name.clone()))
        };
        let others = contacts.belong.iter().filter_map(|belongs| {
            let (mine, other) = match self.is {
                Is::Organization => (belongs.organization, belongs.person),
                Is::Person => (belongs.person, belongs.organization),
            };
            let name = name(other).filter(|_| mine == self.whose)?;
            Some(Other { id: other, name: name.into(), role: belongs.role.clone().into() })
        });
        let mut others: Vec<_> = others.collect();
        others.sort_by_key(|other| (HomePeople::name(other.id, cx).is_none(), other.name.to_lowercase()));
        others
    }

    /// All of them, with a way to add one.
    pub fn draw(this: &Entity<Self>, contacts: &Contacts, cx: &mut App) -> FormGroup {
        let others = this.read(cx).others(contacts, cx);
        this.update(cx, |this, _| this.there = others.iter().map(|other| other.id).collect());
        let this = this.read(cx);
        let (title, hint) = match this.is {
            Is::Organization => ("People", "Add the people you know there, such as a teacher or your contact person."),
            Is::Person => ("Organizations", "Add the school, workplace or club they belong to."),
        };
        let rows: Vec<_> = others.iter().enumerate().map(|(index, other)| this.row(index, other)).collect();
        let group = FormGroup::new().title(title).aside(this.add.clone());
        if rows.is_empty() {
            return group.child(form_block().text_note(&cx.style()).child(hint));
        }
        group.children(rows)
    }

    fn row(&self, index: usize, other: &Other) -> FormOption {
        let (organization, person) = self.pair(other.id);
        let face = Avatar::new(other.name.clone()).of(other.id).size(FORM_PICTURE);
        let (id, is_person) = (other.id, self.is == Is::Organization);
        let face = if is_person { face } else { face.round(ORGANIZATION) };
        let open = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            if is_person { show_person(id, cx) } else { show_outside(id, cx) }
        };
        let words = if other.role.is_empty() { "Add role" } else { "Edit role" };
        let options = vec![Picked::from(words).icon(Icon::Edit), Picked::from("Remove").icon(Icon::Close).divided()];
        let (name, role) = (other.name.clone(), other.role.clone());
        let more = Button::icon_only(("belonging-more", index), Icon::More, format!("Options for {name}"));
        let more = menu(("belonging-menu", index), more, Anchor::TopRight, options, move |index, window, cx| {
            if index == 0 {
                return ask_role(organization, person, &name, &role, window, cx);
            }
            remove(organization, person, &name, &role, cx);
        });
        let row = FormOption::new(("belonging", index), other.name.clone()).picture(face).on_click(open);
        let row = if other.role.is_empty() { row } else { row.text(other.role.clone()) };
        row.child(div().px(px(2.)).child(more))
    }
}

fn say(organization: Uuid, person: Uuid, role: String, cx: &mut App) {
    let session = Account::session(cx);
    let said = online(cx, async move { session.belongs(organization, person, &role).await });
    cx.spawn(async move |cx| {
        if let Err(error) = said.await {
            cx.update(|cx| did_not_work("Couldn't add them.", &error, cx));
        }
    })
    .detach();
}

fn ask_role(organization: Uuid, person: Uuid, name: &str, role: &str, window: &mut Window, cx: &mut App) {
    let save = move |role: String, cx: &mut App| {
        ask_hub(async move |session| session.belongs(organization, person, &role).await.map(drop), cx)
    };
    let ask = AskName::new(format!("Role of {name}"), "Role, such as teacher or student", "Save");
    ask.now(role.to_owned()).can_be_empty().ask(save, |(), _, _| {}, window, cx);
}

/// They can be back at once, with the role that they had.
fn remove(organization: Uuid, person: Uuid, name: &str, role: &str, cx: &mut App) {
    let (name, role) = (name.to_owned(), role.to_owned());
    let session = Account::session(cx);
    let left = online(cx, async move { session.leaves(organization, person).await });
    cx.spawn(async move |cx| {
        let left = left.await;
        cx.update(|cx| match left {
            Ok(()) => gone(
                format!("{name} removed"),
                move |session| async move { session.belongs(organization, person, &role).await.map(drop) },
                cx,
            ),
            Err(error) => did_not_work(&format!("Couldn't remove {name}."), &error, cx),
        });
    })
    .detach();
}
