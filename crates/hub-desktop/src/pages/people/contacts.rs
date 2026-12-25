//! Everybody outside the home that people want to reach. Whoever adds one is the only one who can see them, until they
//! share them. A click on one opens it right in the list.

use std::path::PathBuf;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, ClickEvent, Context, Entity, MouseButton, MouseDownEvent, Role, SharedString, Toggled,
    Window, div, px,
};
use hub_app::{
    Account, HomePeople, Loaded, Offer, ToShare, ask_files, did_not_work, failure, gone, keep_in, online, seen_by_icon,
    seen_by_whom, share,
};
use hub_client::{
    Error, Session,
    protocol::{
        Audience,
        contacts::{Contact, Contacts, ImportContacts, ImportedContacts},
        homes::CONTACTS,
        wiki::WikiCard,
    },
};
use hub_day_ui::{Today, noticed_by};
use hub_ui::{
    ActiveStyle, Avatar, Button, Card, Chosen, Field, Icon, Kind, Notice, Picked, StyledText, Tone, Toolbar,
    chosen_bar, menu, open_menu, screen, smooth,
};
use uuid::Uuid;

use super::{
    ways::{self, Whose},
    wiki,
};

pub struct ContactsPage {
    all: Loaded<Contacts>,
    wiki: Loaded<Vec<WikiCard>>,
    search: Entity<InputState>,
    open: Option<Uuid>,
    chosen: Chosen,
    is_importing: bool,
    /// What came of a file.
    imported: Option<SharedString>,
    trouble: Option<SharedString>,
}

impl ContactsPage {
    pub fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, Self::new)
    }

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        ways::follow(cx, |this: &mut Self| &mut this.all);
        Loaded::follow(cx, &["wiki"], |this: &mut Self| &mut this.wiki, |session| async move { session.wiki().await });
        // What the hub has to say about contacts stands above them.
        let today = Today::of(cx);
        cx.observe(&today, |_, _, cx| cx.notify()).detach();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search contacts"));
        cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        Self {
            all: Loaded::Loading,
            wiki: Loaded::Loading,
            search,
            open: None,
            chosen: Chosen::default(),
            is_importing: false,
            imported: None,
            trouble: None,
        }
    }

    pub fn how_many(&self) -> usize {
        self.all.ready().map_or(0, |all| all.contacts.len())
    }

    /// Shows this one, whatever somebody looked for before.
    pub fn show(&mut self, contact: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |search, cx| search.set_value("", window, cx));
        self.open = Some(contact);
        cx.notify();
    }

    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let offer = Offer("Contacts", &["vcf", "vcard"]);
        let chosen = ask_files("Import contacts", Some(offer), window);
        cx.spawn(async move |this, cx| {
            let paths = chosen.await;
            let _ = this.update(cx, |this, cx| this.read(paths, cx));
        })
        .detach();
    }

    fn read(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() || self.is_importing {
            return;
        }
        (self.is_importing, self.imported, self.trouble) = (true, None, None);
        let session = Account::session(cx);
        let texts = cx.background_spawn(async move {
            // Old phones do not always write UTF-8.
            let read = |path: &PathBuf| std::fs::read(path).map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
            paths.iter().filter_map(|path| read(path).ok()).collect::<Vec<_>>().join("\n")
        });
        cx.spawn(async move |this, cx| {
            let file = ImportContacts { audience: Audience::Private, text: texts.await };
            let Ok(answer) = this.update(cx, |_, cx| online(cx, async move { session.import_contacts(&file).await }))
            else {
                return;
            };
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.is_importing = false;
                match answer {
                    Ok(counts) => this.imported = Some(what_came(counts).into()),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Those that fit what somebody looks for, in the order of the list.
    fn shown(&self, cx: &App) -> Vec<Contact> {
        let words = self.search.read(cx).value().trim().to_lowercase();
        let all = self.all.ready().into_iter().flat_map(|all| &all.contacts);
        all.filter(|contact| contact.words().to_lowercase().contains(&words)).cloned().collect()
    }

    fn choose(&mut self, contact: Uuid, range: bool, cx: &mut Context<Self>) {
        let shown: Vec<Uuid> = self.shown(cx).iter().map(|contact| contact.id).collect();
        if let Some(index) = shown.iter().position(|id| *id == contact) {
            self.chosen.choose(index, range, shown);
        }
        cx.notify();
    }

    /// The picture, which a click puts a check on.
    fn face(&self, contact: &Contact, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = &style.colors;
        let id = contact.id;
        let is_chosen = self.chosen.contains(&id);
        let check = div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border_2()
            .border_color(c.accent)
            .bg(if is_chosen { c.accent } else { c.flyout })
            .child(Icon::Check.size(px(16.)).text_color(if is_chosen { c.on_accent } else { c.accent_text }))
            .when(!is_chosen, |this| this.invisible().group_hover("face", |this| this.visible()));
        div()
            .id("choose")
            .group("face")
            .role(Role::CheckBox)
            .aria_label(format!("Select {}", contact.name))
            .aria_toggled(if is_chosen { Toggled::True } else { Toggled::False })
            .relative()
            .flex_none()
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.choose(id, event.modifiers().shift, cx);
            }))
            .child(Avatar::new(contact.name.clone()).of(id).size(px(34.)))
            .child(check)
    }

    fn row(&self, contact: &Contact, first: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let id = contact.id;
        let is_open = self.open == Some(id);
        // What tells most about them, as long as it is one line.
        let words = contact.about.lines().next().filter(|line| !line.is_empty()).map(str::to_owned);
        let words = words.or_else(|| ways::all(&contact.ways).next().map(|way| way.value.clone()));
        let shared = (contact.audience != Audience::Private).then(|| seen_by_icon(contact.audience));
        let front =
            div()
                .id("contact")
                .role(gpui_kit::Role::Button)
                .aria_label(contact.name.clone())
                .aria_expanded(is_open)
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(14.))
                .py(px(9.))
                .hover(|this| this.bg(c.subtle_hover))
                .active(|this| this.bg(c.subtle_pressed))
                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                    if event.modifiers().shift || event.modifiers().secondary(cx) {
                        return this.choose(id, event.modifiers().shift, cx);
                    }
                    this.open = Some(id).filter(|_| !is_open);
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Right, contact_menu(contact.clone()))
                .child(self.face(contact, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_strong(&style).truncate().child(contact.name.clone()))
                        .children(words.map(|words| {
                            div().text_caption(&style).text_color(c.text_secondary).truncate().child(words)
                        })),
                )
                .children(shared.map(|icon| icon.size(px(14.)).text_color(c.text_tertiary)))
                .child(
                    (if is_open { Icon::ChevronDown } else { Icon::ChevronRight })
                        .size(px(14.))
                        .text_color(c.text_tertiary),
                );
        let details = is_open.then(|| self.details(contact, cx));
        div()
            .id(gpui_kit::ElementId::Uuid(id))
            .when(!first, |this| this.border_t_1().border_color(c.divider))
            .child(front)
            .child(smooth("details").children(details))
            .into_any_element()
    }

    /// Everything about one of them, and what can be done.
    fn details(&self, contact: &Contact, cx: &App) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = &style.colors;
        let is_long = contact.about.contains('\n') || contact.about.chars().count() > 60;
        let about = is_long.then(|| div().px(px(8.)).pb(px(6.)).text_body(&style).child(contact.about.clone()));
        let born = contact.birthday.map(|day| {
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(8.))
                .py(px(5.))
                .child(Icon::Named("birthday").size(px(18.)).text_color(c.accent_text))
                .child(
                    div()
                        .child(div().text_caption(&style).text_color(c.text_secondary).child("Birthday"))
                        .child(div().text_body(&style).child(day.strftime("%-d %B %Y").to_string())),
                )
        });
        let (shared, changed, left) = (contact.clone(), contact.clone(), contact.clone());
        let share = Button::new("share", "Share")
            .icon(Icon::Named("share"))
            .on_click(move |_, window, cx| share_all(std::slice::from_ref(&shared), window, cx));
        let edit = Button::new("edit", "Edit")
            .icon(Icon::Edit)
            .on_click(move |_, window, cx| ways::edit(Whose::Contact(changed.clone()), window, cx));
        let delete =
            Button::new("delete", "Delete").icon(Icon::Delete).on_click(move |_, _, cx| delete(vec![left.clone()], cx));
        div()
            .pl(px(52.))
            .pr(px(10.))
            .pb(px(12.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .children(about)
            .child(ways::lines(&contact.name, &contact.ways, cx))
            .children(born)
            .children(wiki::pages(&contact.name, self.wiki.ready(), cx))
            .child(who_sees(contact, cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .pt(px(8.))
                    .child(share)
                    .child(edit)
                    .child(delete),
            )
    }

    fn list(&self, all: &Contacts, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let found = self.shown(cx);
        if all.contacts.is_empty() {
            return self.none_yet(cx).into_any_element();
        }
        if found.is_empty() {
            let none = div().text_body(&style).text_color(style.colors.text_secondary).child("No matching contacts");
            return none.into_any_element();
        }
        let rows = found.iter().enumerate().map(|(index, contact)| self.row(contact, index == 0, cx));
        let rows: Vec<_> = rows.collect();
        Card::new().flush().child(div().flex().flex_col().children(rows)).into_any_element()
    }

    /// An empty page says what belongs there.
    fn none_yet(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let import = Button::new("import-first", "Import from a file")
            .busy(self.is_importing)
            .on_click(cx.listener(|this, _, window, cx| this.import(window, cx)));
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(12.))
            .pt(px(70.))
            .child(Icon::Phone.size(px(40.)).text_color(style.colors.accent_text))
            .child(div().text_subtitle(&style).child("No contacts yet"))
            .child(div().max_w(px(430.)).text_center().text_body(&style).text_color(style.colors.text_secondary).child(
                "Add colleagues, friends, your doctor or the school. Only you can see them until you share them. \
                     Your phone can export its contacts as a vCard file (.vcf) that you can import here.",
            ))
            .child(div().flex().gap(px(8.)).child(add_button()).child(import))
    }
}

fn what_came(ImportedContacts { added, updated, known }: ImportedContacts) -> String {
    let some = [(added, "added"), (updated, "updated"), (known, "unchanged")];
    let some = some.into_iter().filter(|(number, _)| *number > 0);
    let words: Vec<_> = some.map(|(number, what)| format!("{number} {what}")).collect();
    format!("Contacts imported: {}", words.join(", "))
}

fn add_button() -> Button {
    Button::new("add-contact", "Add contact").primary().icon(Icon::Add).on_click(|_, window, cx| add(window, cx))
}

pub fn add(window: &mut Window, cx: &mut App) {
    ways::edit(Whose::Contact(Contact::new()), window, cx);
}

/// Who can see somebody, and who added them if that was somebody else.
fn who_sees(contact: &Contact, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    let c = &style.colors;
    let added_by = contact.added_by.filter(|by| *by != cx.global::<Account>().me.person.id);
    let added_by = added_by
        .and_then(|by| HomePeople::name(by, cx))
        .map(|name| div().text_caption(&style).text_color(c.text_secondary).child(format!("Added by {name}")));
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .px(px(8.))
        .py(px(5.))
        .child(seen_by_icon(contact.audience).size(px(18.)).text_color(c.accent_text))
        .child(
            div()
                .child(div().text_caption(&style).text_color(c.text_secondary).child("Visible to"))
                .child(div().text_body(&style).child(seen_by_whom(contact.audience, cx)))
                .children(added_by),
        )
}

/// What they are called together, such as in the title of a dialog.
fn things(contacts: &[Contact]) -> String {
    match contacts {
        [one] => format!("“{}”", one.name),
        many => format!("{} contacts", many.len()),
    }
}

fn share_all(contacts: &[Contact], window: &mut Window, cx: &mut App) {
    let all = contacts.iter().map(|contact| (contact.id, contact.audience));
    share(ToShare::all(CONTACTS, all, things(contacts)), window, cx);
}

/// They are gone at once, and come back the way they were if somebody wants that.
fn delete(contacts: Vec<Contact>, cx: &mut App) {
    async fn each<F: Future<Output = Result<(), Error>>>(
        contacts: Vec<Contact>,
        call: impl Fn(Contact) -> F,
    ) -> Result<(), Error> {
        for contact in contacts {
            call(contact).await?;
        }
        Ok(())
    }
    let what = match contacts.as_slice() {
        [one] => one.name.clone(),
        many => things(many),
    };
    let (session, left) = (Account::session(cx), contacts.clone());
    let answer = online(cx, async move {
        each(left, |contact| {
            let session = session.clone();
            async move { session.remove_contact(contact.id).await }
        })
        .await
    });
    let back = async move |session: Session| {
        each(contacts, |contact| {
            let session = session.clone();
            async move { session.save_contact(&contact).await }
        })
        .await
    };
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| match answer {
            Ok(()) => gone(format!("{what} deleted"), back, cx),
            Err(error) => did_not_work(&format!("Couldn't delete {what}."), &error, cx),
        });
    })
    .detach();
}

/// What can be done with one of them, with a right click.
fn contact_menu(contact: Contact) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    move |event, window, cx| {
        cx.stop_propagation();
        let options = vec![
            Picked::from("Edit").icon(Icon::Edit),
            Picked::from("Share").icon(Icon::Named("share")),
            Picked::from("Delete").icon(Icon::Delete).divided(),
        ];
        let contact = contact.clone();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| match index {
            0 => ways::edit(Whose::Contact(contact.clone()), window, cx),
            1 => share_all(std::slice::from_ref(&contact), window, cx),
            _ => delete(vec![contact.clone()], cx),
        };
        open_menu(event.position, options, pick, window, cx);
    }
}

impl ContactsPage {
    /// What can be done with those that somebody has chosen.
    fn choices(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let all = self.all.ready().into_iter().flat_map(|all| &all.contacts);
        let chosen: Vec<Contact> = all.filter(|contact| self.chosen.contains(&contact.id)).cloned().collect();
        self.chosen.keep(chosen.iter().map(|contact| contact.id).collect::<Vec<_>>());
        let (shared, left) = (chosen.clone(), chosen.clone());
        let share = Button::new("chosen-share", "Share")
            .icon(Icon::Named("share"))
            .kind(Kind::Subtle)
            .on_click(move |_, window, cx| share_all(&shared, window, cx));
        let delete = Button::new("chosen-delete", "Delete").icon(Icon::Delete).kind(Kind::Subtle).on_click(
            cx.listener(move |this, _, _, cx| {
                this.chosen.clear();
                delete(left.clone(), cx);
                cx.notify();
            }),
        );
        let none = cx.listener(|this, _: &ClickEvent, _, cx| {
            this.chosen.clear();
            cx.notify();
        });
        let actions = |_: &mut Window, _: &mut App| vec![share.into_any_element(), delete.into_any_element()];
        chosen_bar(chosen.len(), actions, none, window, cx)
    }
}

impl Render for ContactsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let body = match self.all.ready().cloned() {
            Some(all) => self.list(&all, cx),
            None => self.all.show(cx, |_| div().into_any_element()),
        };
        let imported = self.imported.clone().map(|words| {
            Notice::new(Tone::Success, words).text("Only you can see imported contacts. You can share each of them.")
        });
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, words));
        let this = cx.entity();
        let more = Button::icon_only("contacts-more", Icon::More, "More");
        let options = vec![
            Picked::from("Select all").icon(Icon::Check),
            Picked::from("Import from a file").icon(Icon::Named("package")),
        ];
        let more = menu("contacts-menu", more, Anchor::TopRight, options, move |index, window, cx| {
            this.update(cx, |this, cx| match index {
                0 => {
                    let shown: Vec<Uuid> = this.shown(cx).iter().map(|contact| contact.id).collect();
                    this.chosen.choose_all(shown);
                    cx.notify();
                }
                _ => this.import(window, cx),
            });
        });
        let search = div().w(px(220.)).child(Field::new(&self.search, "Search contacts").bare().icon(Icon::Search));
        let toolbar = Toolbar::new("Contacts").inner().right(search).right(more).right(add_button().folds());
        let noticed = noticed_by(&Today::of(cx), CONTACTS, cx);
        let choices = self.choices(window, cx);
        let page = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .max_w(px(820.))
            .mx_auto()
            .child(smooth("noticed").in_gap(px(12.)).children(noticed))
            .child(smooth("said").in_gap(px(12.)).children(trouble.or(imported)))
            .child(body);
        let list = div().id("contacts").size_full().overflow_y_scroll().px(px(24.)).pt(px(16.)).pb(px(28.)).child(page);
        screen(toolbar, div().relative().size_full().child(list).children(choices), cx).bg(style.colors.pane)
    }
}
