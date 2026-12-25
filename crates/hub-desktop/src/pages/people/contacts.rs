//! Everybody outside the home that people want to reach: those of the family and those of whoever looks. A click on one
//! opens it right in the list.

use std::path::PathBuf;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, Context, Entity, MouseButton, MouseDownEvent, SharedString, Window, div, px};
use hub_app::{
    Account, Loaded, Offer, ask_files, ask_for_whom, can_undo, did_not_work, failure, gone, keep_in, online, seen_by,
    seen_by_icon,
};
use hub_client::{
    Session,
    protocol::{
        Audience,
        contacts::{Contact, Contacts, ImportContacts, ImportedContacts, Ways},
        wiki::WikiCard,
    },
};
use hub_ui::{
    ActiveStyle, Avatar, Button, Card, Field, Icon, Notice, Picked, StyledText, Tone, Toolbar, menu, open_menu, screen,
    smooth,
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

    fn row(&self, contact: &Contact, first: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let id = contact.id;
        let is_open = self.open == Some(id);
        // What tells most about them, as long as it is one line.
        let words = contact.about.lines().next().filter(|line| !line.is_empty()).map(str::to_owned);
        let words = words.or_else(|| ways::all(&contact.ways).next().map(|way| way.value.clone()));
        let limited = (contact.audience != Audience::Home).then(|| seen_by_icon(contact.audience));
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
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open = Some(id).filter(|_| !is_open);
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Right, contact_menu(contact.clone()))
                .child(Avatar::new(contact.name.clone()).of(id).size(px(34.)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_strong(&style).truncate().child(contact.name.clone()))
                        .children(words.map(|words| {
                            div().text_caption(&style).text_color(c.text_secondary).truncate().child(words)
                        })),
                )
                .children(limited.map(|icon| icon.size(px(14.)).text_color(c.text_tertiary)))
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
        let who = match contact.audience {
            Audience::Home => "Everyone at home can see and change this contact.",
            Audience::Private => "Only you can see this contact.",
            Audience::Circle(_) => "Everyone in the group can see and change this contact.",
        };
        let (changed, left) = (contact.clone(), contact.clone());
        let edit = Button::new("edit", "Edit")
            .icon(Icon::Edit)
            .on_click(move |_, window, cx| ways::edit(Whose::Contact(changed.clone()), window, cx));
        let delete =
            Button::new("delete", "Delete").icon(Icon::Delete).on_click(move |_, _, cx| delete(left.clone(), cx));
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
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .pt(px(8.))
                    .child(edit)
                    .child(delete)
                    .child(div().text_caption(&style).text_color(c.text_secondary).child(who)),
            )
    }

    fn list(&self, all: &Contacts, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let words = self.search.read(cx).value().trim().to_lowercase();
        let fits = |contact: &&Contact| {
            let ways = ways::all(&contact.ways).any(|way| way.value.to_lowercase().contains(&words));
            ways || [&contact.name, &contact.about].iter().any(|text| text.to_lowercase().contains(&words))
        };
        let found: Vec<&Contact> = all.contacts.iter().filter(fits).collect();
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
                "Add your doctor, the school, a babysitter or friends. Your phone can export its contacts as a \
                     vCard file (.vcf) that you can import here.",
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
    let contact = Contact {
        id: Uuid::now_v7(),
        audience: Audience::Home,
        name: String::new(),
        about: String::new(),
        birthday: None,
        ways: Ways::default(),
    };
    ways::edit(Whose::Contact(contact), window, cx);
}

/// It is gone at once, and comes back the way it was if somebody wants that.
fn delete(contact: Contact, cx: &mut App) {
    let (id, name) = (contact.id, contact.name.clone());
    let session = Account::session(cx);
    let answer = online(cx, async move { session.remove_contact(id).await });
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| match answer {
            Ok(()) => {
                gone(format!("{name} deleted"), move |session| async move { session.save_contact(&contact).await }, cx)
            }
            Err(error) => did_not_work("The contact wasn't deleted.", &error, cx),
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
            Picked::from("Visible to…").icon(seen_by_icon(contact.audience)).note(seen_by(contact.audience, cx)),
            Picked::from("Delete").icon(Icon::Delete).divided(),
        ];
        let contact = contact.clone();
        let at = event.position;
        let pick = move |index: usize, window: &mut Window, cx: &mut App| match index {
            0 => ways::edit(Whose::Contact(contact.clone()), window, cx),
            1 => {
                let (now, contact) = (contact.audience, contact.clone());
                let show_to = move |audience, _: &mut Window, cx: &mut App| {
                    let (moved, before) = (Contact { audience, ..contact.clone() }, contact.clone());
                    let session = Account::session(cx);
                    let answer = online(cx, async move { session.save_contact(&moved).await });
                    cx.spawn(async move |cx| {
                        let answer = answer.await;
                        cx.update(|cx| match answer {
                            Ok(()) => can_undo(async move |session: Session| session.save_contact(&before).await, cx),
                            Err(error) => did_not_work("The contact wasn't changed.", &error, cx),
                        });
                    })
                    .detach();
                };
                ask_for_whom(at, Some(now), show_to, window, cx);
            }
            _ => delete(contact.clone(), cx),
        };
        open_menu(event.position, options, pick, window, cx);
    }
}

impl Render for ContactsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        let options = vec![Picked::from("Import from a file").icon(Icon::Named("package"))];
        let more = menu("contacts-menu", more, Anchor::TopRight, options, move |_, window, cx| {
            this.update(cx, |this, cx| this.import(window, cx));
        });
        let search = div().w(px(220.)).child(Field::new(&self.search, "Search contacts").bare().icon(Icon::Search));
        let toolbar = Toolbar::new("Contacts").inner().right(search).right(more).right(add_button().folds());
        let page = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .max_w(px(820.))
            .mx_auto()
            .child(smooth("said").in_gap(px(12.)).children(trouble.or(imported)))
            .child(body);
        screen(
            toolbar,
            div().id("contacts").size_full().overflow_y_scroll().px(px(24.)).pt(px(16.)).pb(px(28.)).child(page),
            cx,
        )
        .bg(style.colors.pane)
    }
}
