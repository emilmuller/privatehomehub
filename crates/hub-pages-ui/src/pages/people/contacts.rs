//! Everybody who doesn't live here, or all organizations. Whoever adds one says who can see it. They are in a list, with the
//! selected one beside it.

use std::{
    cell::Cell,
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
    path::PathBuf,
};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, ClickEvent, Context, ElementId, Entity, EventEmitter, FocusHandle, KeyDownEvent,
    MouseButton, MouseDownEvent, Pixels, Role, ScrollStrategy, SharedString, Toggled, UniformListScrollHandle, Window,
    div, px, size, uniform_list,
};
use hub_app::{
    AccessChip, Account, AskHub, HomePeople, Loaded, Offer, OtherHomes, ToShare, ask_files, did_not_work, each,
    each_of, failure, gone, keep_in, online, open_address, picture_of_contact, seen_sign, share,
};
use hub_attachments_ui::AttachmentList;
use hub_calendar_ui::{With, next_with};
use hub_client::{
    Session,
    protocol::{
        Audience,
        contacts::{Contact, Contacts, ImportContacts, Is, PictureFrom},
        homes::CONTACTS,
        search::Named,
        wiki::WikiCard,
    },
};
use hub_day_ui::{Today, noticed_by};
use hub_fields_ui::Details;
use hub_files_ui::{Shown, choose_picture_of_contact, photos_of, show_photo};
use hub_ui::{
    ActiveStyle, Avatar, Button, CARD_EDGE, Changeable, Chosen, Edge, Faces, Field, FormGroup, Icon, Kind, Link,
    ListKey, ListKeys, Notice, ORGANIZATION, Order, PAGE_EDGE, Picked, Scrolls, StyledText, Tone, Toolbar, Tools,
    chosen_bar, empty_page, form_row, high, list_room, list_title, main_row, menu, motion::Appears, on_page, open_menu,
    page_width, pt, screen, screen_about, shortcut, side, smooth, with_bar,
};
use hub_views::people::{imported, relation, usually_seen_by};
use uuid::Uuid;

use super::{
    belonging::Belonging,
    firsts, moving,
    ways::{self, Whose},
    wiki,
};

const LIST: f32 = 300.;
const ROW: f32 = 54.;
/// How large the pictures in the list are.
const FACE: f32 = 34.;
/// How many of those that somebody has chosen are there to see.
const FACES: usize = 5;
/// With less room than this, there is either the list or one contact.
const BOTH: f32 = 620.;

/// What the two lists are called.
pub const OTHERS: &str = "Other people";
pub const ORGANIZATIONS: &str = "Organizations";

pub fn called(is: Is) -> &'static str {
    match is {
        Is::Person => OTHERS,
        Is::Organization => ORGANIZATIONS,
    }
}

pub const fn icon(is: Is) -> Icon {
    match is {
        Is::Person => Icon::Person,
        Is::Organization => Icon::Named("building"),
    }
}

pub struct ContactsPage {
    all: Loaded<Contacts>,
    /// Which of them the list has.
    is: Is,
    /// Somebody wants to see this one, but nobody knows yet what it is.
    wanted: Option<Uuid>,
    wiki: Loaded<Vec<WikiCard>>,
    search: Entity<InputState>,
    keys: ListKeys,
    /// Around what is known about the selected one.
    page: FocusHandle,
    scroll: UniformListScrollHandle,
    order: Order<Uuid>,
    /// The one in the list that somebody went to last.
    here: Option<Uuid>,
    /// Which row that was. Once it is deleted, the next one takes its place.
    row: Cell<usize>,
    /// Whether that one takes the place of the list, where there is no room for both.
    is_open: bool,
    has_both: bool,
    with: Option<Beside>,
    chosen: Chosen,
    is_importing: bool,
    /// What came of a file.
    imported: Option<SharedString>,
    trouble: Option<SharedString>,
}

/// Somebody goes back to the list on the left with the keyboard.
pub struct ToPeople;

impl EventEmitter<ToPeople> for ContactsPage {}

/// What belongs to the one that is beside the list.
struct Beside {
    id: Uuid,
    events: Entity<With>,
    photos: Entity<Shown>,
    belonging: Entity<Belonging>,
    details: Entity<Details>,
    attachments: Entity<AttachmentList>,
}

impl ContactsPage {
    pub fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, Self::new)
    }

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        ways::follow(cx, |this: &mut Self| &mut this.all);
        cx.observe_self(|this, cx| this.find_wanted(cx)).detach();
        Loaded::follow(cx, &["wiki"], |this: &mut Self| &mut this.wiki, |session| async move { session.wiki().await });
        // What the hub has to say about contacts stands above them.
        let today = Today::of(cx);
        cx.observe(&today, |_, _, cx| cx.notify()).detach();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.row.set(0);
                this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }
        })
        .detach();
        let scroll = UniformListScrollHandle::new();
        Self {
            all: Loaded::Loading,
            is: Is::Person,
            wanted: None,
            wiki: Loaded::Loading,
            search,
            keys: ListKeys::long("Contacts", &scroll, cx),
            page: cx.focus_handle().tab_index(0),
            scroll,
            order: Order::default(),
            here: None,
            row: Cell::default(),
            is_open: false,
            has_both: true,
            with: None,
            chosen: Chosen::default(),
            is_importing: false,
            imported: None,
            trouble: None,
        }
    }

    /// Everybody who doesn't live here, and all organizations.
    pub fn all(&self) -> &[Contact] {
        self.all.ready().map_or(&[], |all| &all.contacts)
    }

    /// Which of them the list has.
    pub fn is(&self) -> Is {
        self.is
    }

    /// Has the list show the others.
    pub fn turn_to(&mut self, is: Is, window: &mut Window, cx: &mut Context<Self>) {
        if self.is == is {
            return;
        }
        (self.is, self.here, self.is_open, self.wanted) = (is, None, false, None);
        self.row.set(0);
        self.chosen.clear();
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.search.update(cx, |search, cx| search.set_value("", window, cx));
        cx.notify();
    }

    /// The keys go to the list from now on.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.keys.focus(window, cx);
    }

    /// Shows this one, whatever somebody looked for before.
    pub fn show(&mut self, contact: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |search, cx| search.set_value("", window, cx));
        (self.here, self.is_open, self.wanted) = (Some(contact), true, Some(contact));
        self.chosen.clear();
        self.find_wanted(cx);
        cx.notify();
    }

    /// Goes to the list that has it, once that is known.
    fn find_wanted(&mut self, cx: &mut Context<Self>) {
        let Some(wanted) = self.wanted else { return };
        let Some(is) = self.all().iter().find(|contact| contact.id == wanted).map(|contact| contact.is) else { return };
        (self.is, self.wanted) = (is, None);
        if let Some(index) = self.shown(cx).iter().position(|one| one.id == wanted) {
            self.scroll.scroll_to_item(index, ScrollStrategy::Center);
        }
        cx.notify();
    }

    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let offer = Offer("Contact files", &["vcf", "vcard"]);
        let chosen = ask_files("Import from a file", Some(offer), window);
        cx.spawn(async move |this, cx| {
            let paths = chosen.await;
            let _ = this.update(cx, |this, cx| this.read(paths, cx));
        })
        .detach();
    }

    fn read(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let texts = online(cx, async move {
            // Old phones do not always write UTF-8.
            let mut texts = Vec::new();
            for path in paths {
                if let Ok(bytes) = hub_disk::read(&path).await {
                    texts.push(String::from_utf8_lossy(&bytes).into_owned());
                }
            }
            texts.join("\n")
        });
        cx.spawn(async move |this, cx| {
            let text = texts.await;
            let _ = this.update(cx, |this, cx| this.bring(text, cx));
        })
        .detach();
    }

    /// Adds everybody in the text of a file, and says how many came.
    pub fn bring(&mut self, text: String, cx: &mut Context<Self>) {
        if self.is_importing {
            return;
        }
        (self.is_importing, self.imported, self.trouble) = (true, None, None);
        let session = Account::session(cx);
        let file = ImportContacts { audience: Audience::Private, text };
        cx.ask(async move { session.import_contacts(&file).await }, |this, answer, cx| {
            this.is_importing = false;
            match answer {
                Ok(counts) => this.imported = Some(imported(counts).into()),
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
        cx.notify();
    }

    /// Those that fit what somebody looks for, in the order of the list.
    fn shown(&self, cx: &App) -> Vec<Contact> {
        let words = self.search.read(cx).value().trim().to_lowercase();
        let Some(all) = self.all.ready() else { return Vec::new() };
        let fits = |contact: &&Contact| {
            if contact.is != self.is {
                return false;
            }
            let relation = relation(contact.id, all).unwrap_or_default();
            relation.to_lowercase().contains(&words) || contact.words().to_lowercase().contains(&words)
        };
        all.contacts.iter().filter(fits).cloned().collect()
    }

    /// The selected one of these. Beside the list, that is the first one until somebody goes to another.
    fn selected<'a>(&self, shown: &'a [Contact]) -> Option<&'a Contact> {
        if let Some(row) = shown.iter().position(|contact| Some(contact.id) == self.here) {
            self.row.set(row);
        } else if !self.has_both {
            return None;
        }
        shown.get(self.row.get()).or(shown.last())
    }

    fn select(&mut self, contact: Uuid, cx: &mut Context<Self>) {
        self.here = Some(contact);
        self.chosen.clear();
        if let Some(index) = self.shown(cx).iter().position(|one| one.id == contact) {
            self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    fn choose(&mut self, contact: Uuid, range: bool, cx: &mut Context<Self>) {
        let shown: Vec<Uuid> = self.shown(cx).iter().map(|contact| contact.id).collect();
        if let Some(index) = shown.iter().position(|id| *id == contact) {
            self.chosen.choose(index, range, shown);
        }
        cx.notify();
    }

    fn choose_all(&mut self, cx: &mut Context<Self>) {
        let shown = self.shown(cx);
        self.chosen.choose_all(shown.iter().map(|contact| contact.id));
        cx.notify();
    }

    fn on_click(&mut self, contact: Uuid, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.keys.focus(window, cx);
        let with = event.modifiers();
        if !with.shift && !with.secondary(cx) {
            self.is_open = true;
            return self.select(contact, cx);
        }
        // The selected one belongs to them, as it does in a list of files.
        if self.chosen.is_empty()
            && let Some(selected) = self.selected(&self.shown(cx)).map(|contact| contact.id)
        {
            self.chosen.only(selected);
        }
        self.choose(contact, with.shift, cx);
    }

    /// What the keys and the menu are about: everything that somebody has chosen, or the selected one.
    fn meant(&self, cx: &App) -> Vec<Contact> {
        let shown = self.shown(cx);
        if self.chosen.is_empty() {
            return self.selected(&shown).cloned().into_iter().collect();
        }
        let all = self.all.ready().into_iter().flat_map(|all| &all.contacts);
        all.filter(|contact| self.chosen.contains(&contact.id)).cloned().collect()
    }

    fn on_key(&mut self, key: &ListKey<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        match key {
            ListKey::Select(contact) => self.select(*contact, cx),
            ListKey::Open(contact) => {
                let has_both = self.has_both;
                self.select(*contact, cx);
                self.is_open = true;
                // On to what can be done with it.
                if has_both {
                    window.focus(&self.page, cx);
                    window.focus_next(cx);
                }
            }
            ListKey::Rename(_) => {
                if let [contact] = &self.meant(cx)[..] {
                    ways::edit(Whose::Contact(contact.clone()), window, cx);
                }
            }
            ListKey::Delete(_) => {
                delete(self.meant(cx), cx);
                self.chosen.clear();
                cx.notify();
            }
            ListKey::Fold(_) => cx.emit(ToPeople),
            ListKey::Close if !self.chosen.is_empty() => {
                self.chosen.clear();
                cx.notify();
            }
            _ => {}
        }
    }

    fn keys(cx: &Context<Self>) -> impl Fn(ListKey<Uuid>, &mut Window, &mut App) + use<> {
        let this = cx.weak_entity();
        move |key, window, cx| {
            let _ = this.update(cx, |this, cx| this.on_key(&key, window, cx));
        }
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
            .rounded(corners(contact.is, FACE))
            .border_2()
            .border_color(c.accent)
            .bg(if is_chosen { c.accent_ground } else { c.flyout })
            .child(Icon::Check.size(px(16.)).text_color(if is_chosen { c.on_accent } else { c.accent_text }))
            .when(!is_chosen, |this| this.opacity(0.).group_hover("face", |this| this.opacity(1.)));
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
            .child(picture(contact, FACE))
            .child(check)
    }

    /// What tells most about somebody, as long as it is one line.
    pub fn words(&self, contact: &Contact) -> String {
        let words = contact.about.lines().next().filter(|line| !line.is_empty()).map(str::to_owned);
        let words = words.or_else(|| ways::all(&contact.ways).next().map(|way| way.value.clone()));
        [self.relation(contact.id), words].into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }

    fn row(&self, contact: &Contact, is_selected: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let id = contact.id;
        let about = if self.chosen.contains(&id) { self.meant(cx) } else { vec![contact.clone()] };
        let words = self.words(contact);
        let sign = seen_sign(("contact-seen", id.as_u64_pair().1), contact.audience, cx);
        let row = div()
            .id(ElementId::Uuid(id))
            .aria_label(contact.name.clone())
            .flex()
            .items_center()
            .gap(px(12.))
            .w_full()
            .h(high(ROW))
            .px(px(10.))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| this.on_click(id, event, window, cx)))
            .on_mouse_down(MouseButton::Right, contact_menu(about))
            .child(self.face(contact, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_strong(&style).truncate().child(contact.name.clone()))
                    .when(!words.is_empty(), |this| this.child(div().text_caption(&style).truncate().child(words))),
            )
            .child(sign);
        let row = div().w_full().child(self.keys.row(row, is_selected, cx));
        self.order.cell(&id, size(px(0.), high(ROW)), row).into_any_element()
    }

    /// The rows, or why there are none.
    fn rows(&self, shown: &[Contact], cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        if shown.is_empty() {
            let none = div().px(px(16.)).pt(px(8.)).text_note(&style).child("No results");
            return none.into_any_element();
        }
        let rows = cx.processor(|this: &mut Self, range: Range<usize>, _: &mut Window, cx: &mut Context<Self>| {
            let shown = this.shown(cx);
            let here = this.selected(&shown).filter(|_| this.chosen.is_empty()).map(|contact| contact.id);
            let rows = shown.get(range).into_iter().flatten().map(|contact| {
                let is_selected = here == Some(contact.id) || this.chosen.contains(&contact.id);
                main_row(is_selected, cx, |cx| this.row(contact, is_selected, cx))
            });
            rows.collect::<Vec<_>>()
        });
        let list = uniform_list("contacts", shown.len(), rows).track_scroll(&self.scroll);
        with_bar(list.size_full().px(px(6.)), &self.scroll).into_any_element()
    }

    /// Everybody, with what the hub has to say about them above. `is_alone` if there is nothing beside it.
    fn list(&self, shown: &[Contact], is_alone: bool, cx: &mut Context<Self>) -> AnyElement {
        let (this, is) = (cx.entity(), self.is);
        let options = vec![
            Picked::from("Select all").icon(Icon::Check).keys(shortcut("Ctrl+A")),
            Picked::from("Import from a file").icon(Icon::Named("package")),
        ];
        let more = Button::icon_only("contacts-more", Icon::More, "More");
        let more = menu("contacts-menu", more, Anchor::TopRight, options, move |index, window, cx| {
            this.update(cx, |this, cx| match index {
                0 => this.choose_all(cx),
                _ => this.import(window, cx),
            });
        });
        let head = match is_alone {
            true => Toolbar::new(called(is)).inner().right(more).right(add_button(is).folds()).into_any_element(),
            false => {
                let sign = if is == Is::Person { Icon::PersonAdd } else { Icon::Add };
                let add = Button::icon_only("add-contact", sign, ways::add_words(is))
                    .on_click(move |_, window, cx| add(is, window, cx));
                list_title(called(is), Tools::new().tool(more).tool(add), cx).into_any_element()
            }
        };
        let rows: Vec<(Uuid, SharedString)> =
            shown.iter().map(|contact| (contact.id, contact.name.clone().into())).collect();
        let clear = cx.listener(|this, (): &(), window, cx| {
            this.search.update(cx, |search, cx| search.set_value("", window, cx));
        });
        let clear = move |window: &mut Window, cx: &mut App| clear(&(), window, cx);
        let search =
            Field::new(&self.search, format!("Search {}", called(is).to_lowercase())).bare().icon(Icon::Search);
        let search = self.keys.field_over(div().child(search), rows.clone(), Self::keys(cx), clear);
        let noticed = noticed_by(&Today::of(cx), CONTACTS, cx);
        let imported = self.imported.clone().map(|words| {
            let words = Notice::new(Tone::Success, words);
            words.text("Only you can see the people and organizations you import. You can share each of them.")
        });
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, words));
        let above = div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(10.))
            .px(px(12.))
            .pb(px(8.))
            .child(search)
            .child(smooth("noticed").in_gap(px(10.)).children(noticed))
            .child(smooth("said").in_gap(px(10.)).children(trouble.or(imported)));
        let here = self.selected(shown).map(|contact| contact.id);
        let whole = div().size_full().flex().flex_col();
        let rest = whole.child(above.pt(px(12.))).child(div().flex_1().min_h_0().child(self.rows(shown, cx)));
        let list = div().size_full().flex().flex_col().child(head).child(div().flex_1().min_h_0().child(rest));
        // Beside another page, the list lies on one of its own already.
        let list = if is_alone { on_page(list) } else { list };
        self.keys
            .over(list, rows, here.as_ref(), Self::keys(cx), cx)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.keys.is_focused(window) && event.keystroke.key == "a" && event.keystroke.modifiers.secondary(cx)
                {
                    cx.stop_propagation();
                    this.choose_all(cx);
                }
            }))
            .into_any_element()
    }

    /// What is beside the list, or in its place.
    fn beside(&mut self, shown: &[Contact], window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let bare = || Toolbar::new("").inner();
        if self.chosen.len() > 1 {
            let chosen = shown.iter().filter(|contact| self.chosen.contains(&contact.id));
            let faces = chosen.take(FACES).enumerate().map(|(index, contact)| {
                div()
                    .when(index > 0, |this| this.ml(px(-16.)))
                    .rounded(corners(contact.is, 60.))
                    .border_2()
                    .border_color(style.colors.pane)
                    .child(picture(contact, 56.))
            });
            let faces: Vec<_> = faces.collect();
            let several = div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(12.))
                .pb(px(60.))
                .child(div().flex().children(faces))
                .child(div().text_title(&style).child(how_many(self.chosen.len(), Some(self.is))));
            return screen(bare(), several, cx).into_any_element();
        }
        let Some(contact) = self.selected(shown) else {
            return screen(bare(), div(), cx).into_any_element();
        };
        if self.with.as_ref().is_none_or(|with| with.id != contact.id || with.belonging.read(cx).is != contact.is) {
            let (events, photos) = (next_with(contact.id, cx), photos_of(contact.id, cx));
            cx.observe(&events, |_, _, cx| cx.notify()).detach();
            cx.observe(&photos, |_, _, cx| cx.notify()).detach();
            let belonging = cx.new(|cx| Belonging::new(contact.id, contact.is, window, cx));
            let details = cx.new(|cx| Details::new(contact.id, contact.name.clone(), cx));
            cx.observe(&details, |_, _, cx| cx.notify()).detach();
            let attachments = AttachmentList::for_group(Named::thing(contact.id), contact.audience, cx);
            cx.observe(&attachments, |_, _, cx| cx.notify()).detach();
            self.with = Some(Beside { id: contact.id, events, photos, belonging, details, attachments });
        }
        if let Some(with) = &self.with {
            with.attachments.update(cx, |attachments, cx| attachments.is_for(contact.audience, cx));
        }
        let toolbar = match self.has_both {
            true => bare(),
            false => {
                let back = cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.is_open = false;
                    this.keys.focus(window, cx);
                    cx.notify();
                });
                Toolbar::new(contact.name.clone()).inside(called(self.is), back).inner()
            }
        };
        let (shared, changed, left) = (contact.clone(), contact.clone(), contact.clone());
        let share = Button::new("share", "Share")
            .icon(Icon::Named("share"))
            .kind(Kind::Subtle)
            .folds()
            .on_click(move |_, window, cx| share_all(std::slice::from_ref(&shared), window, cx));
        let edit = Button::new("edit", "Edit")
            .icon(Icon::Edit)
            .kind(Kind::Subtle)
            .folds()
            .on_click(move |_, window, cx| ways::edit(Whose::Contact(changed.clone()), window, cx));
        let delete = Button::icon_only("delete", Icon::Delete, "Delete")
            .on_click(move |_, _, cx| delete(vec![left.clone()], cx));
        let toolbar = toolbar.right(share).right(edit).right(delete);
        let page =
            div().id(("contact", contact.id.as_u64_pair().1)).track_focus(&self.page).size_full().scrolls().child(
                div()
                    .max_w(px(600.))
                    .mx_auto()
                    .px(PAGE_EDGE)
                    .pt(px(8.))
                    .pb(px(36.))
                    .child(self.details(contact, cx))
                    .appears(ElementId::Uuid(contact.id)),
            );
        let page = div().id("contact-page").relative().size_full().child(page);
        let page = match &self.with {
            Some(with) => AttachmentList::takes_drops(&with.attachments, page, cx),
            None => page,
        };
        screen_about(Some(contact.id), &contact.name, toolbar, page, cx).into_any_element()
    }

    /// What somebody is to whoever looks.
    fn relation(&self, contact: Uuid) -> Option<String> {
        relation(contact, self.all.ready()?)
    }

    /// Everything about one of them.
    fn details(&self, contact: &Contact, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = &style.colors;
        let about = (!contact.about.is_empty()).then(|| div().text_note(&style).child(contact.about.clone()));
        let changed = contact.clone();
        let label = if Faces::knows(contact.id, cx) { ways::CHANGE_PICTURE } else { ways::ADD_PICTURE };
        let face = Changeable::new("picture", label, picture(contact, 76.), move |_, window, cx| {
            choose_picture_of_contact(&changed, window, cx);
        });
        let face = if contact.is == Is::Person { face.round(Faces::round(contact.id, cx)) } else { face };
        let head = div().flex().items_center().gap(px(18.)).px(px(8.)).pb(px(16.)).child(face).child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().heading(&style, pt(28.)).child(contact.name.clone()))
                .children(self.relation(contact.id).map(|words| div().text_note(&style).child(words)))
                .children(about),
        );
        let known = |icon: Icon, name: &'static str, words: String| {
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .px(CARD_EDGE)
                .py(px(8.))
                .child(icon.size(px(18.)).text_color(c.accent_text))
                .child(
                    div()
                        .child(div().text_caption(&style).text_color(c.text_secondary).child(name))
                        .child(div().text_body(&style).child(words)),
                )
        };
        let born = contact.birthday;
        let born = born.map(|day| known(Icon::Named("birthday"), "Birthday", day.strftime("%-d %B %Y").to_string()));
        let hours = (!contact.hours.is_empty()).then(|| known(Icon::Clock, "Opening hours", contact.hours.clone()));
        let all = self.all.ready();
        let own = all.map(|all| ways::own_lines(contact.id, &contact.name, all, cx)).unwrap_or_default();
        let mut rows = ways::lines(&contact.name, &contact.ways, cx);
        rows.extend(own);
        let has_ways = !rows.is_empty() || hours.is_some() || born.is_some();
        let ways = FormGroup::new().title("Contact details").children(rows).children(hours).children(born);
        // An organization is the same to everyone, such as the school, and that is in its description.
        let has_relation = contact.is == Is::Person || self.relation(contact.id).is_some();
        let all_known = all.filter(|_| has_relation);
        let relation = all_known.map(|all| ways::relation_link(contact.id, contact.name.clone().into(), all));
        let (ways, links) = match has_ways {
            true => (Some(relation.into_iter().fold(ways, FormGroup::aside)), Vec::new()),
            false => (None, relation.into_iter().collect()),
        };
        let added_by = contact.added_by.filter(|by| *by != cx.global::<Account>().me.person.id);
        let added_by = added_by.and_then(|by| HomePeople::name(by, cx)).map(|name| format!("Added by {name}."));
        let sees = AccessChip::new("contact-access", Named::thing(contact.id), contact.audience).plain();
        let sees = FormGroup::new().child(form_row("Visible to", sees, cx));
        let sees = sees.children(picture_from(contact.id, cx).map(|from| form_row("Picture", from, cx)));
        let sees = if let Some(words) = added_by { sees.note(words) } else { sees };
        // Most of them are in neither, so these come only with something in them.
        let with = self.with.as_ref();
        let details = with.map(|with| with.details.clone()).filter(|details| !details.read(cx).is_empty());
        let attachments = with.map(|with| &with.attachments).filter(|attachments| !attachments.read(cx).is_empty(cx));
        let attachments = attachments.map(|attachments| AttachmentList::group(attachments, cx));
        let firsts = with.and_then(|with| firsts(links, all, &with.belonging, &with.details, &with.attachments, cx));
        let (events, photos) = match &self.with {
            Some(Beside { events, photos, .. }) => {
                let shown = photos.clone();
                let photos = (!photos.read(cx).is_empty()).then(|| {
                    let title = div().px(CARD_EDGE).text_strong(&style).child("Photos");
                    div().flex().flex_col().gap(px(8.)).child(title).child(shown)
                });
                ((!events.read(cx).is_empty(cx)).then(|| smooth("next").child(events.clone())), photos)
            }
            None => (None, None),
        };
        let belonging = self.with.as_ref().map(|with| with.belonging.clone());
        let belonging = belonging.zip(all.cloned()).and_then(|(belonging, all)| Belonging::draw(&belonging, &all, cx));
        const GAP: Pixels = px(20.);
        div()
            .flex()
            .flex_col()
            .gap(GAP)
            .child(head)
            .children(ways)
            .children(belonging)
            .children(details)
            .children(wiki::pages(&contact.name, self.wiki.ready(), cx))
            .children(attachments)
            .children(firsts)
            .child(sees)
            .child(smooth("upcoming").in_gap(GAP).children(events))
            .child(smooth("photos").in_gap(GAP).children(photos))
            .children((contact.is == Is::Person).then(|| moving::in_row(contact, cx)))
    }

    /// An empty page says what belongs there.
    fn none_yet(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let import = Button::new("import-first", "Import from a file")
            .busy(self.is_importing)
            .on_click(cx.listener(|this, _, window, cx| this.import(window, cx)));
        let (title, words) = match self.is {
            Is::Person => (
                "No other people yet",
                "Add friends, relatives, neighbors and colleagues, with their phone number, address and birthday. Only \
                 you can see them until you share them. Your phone can export its contacts as a vCard file (.vcf) that \
                 you can import here.",
            ),
            Is::Organization => (
                "No organizations yet",
                "Add the school, the doctor, a club or a plumber, with their phone number, opening hours and the people \
                 you know there. Your assistant can look up what you don't have.",
            ),
        };
        empty_page(icon(self.is), title, words, cx)
            .child(div().flex().gap(px(8.)).pt(px(8.)).child(add_button(self.is)).child(import))
    }
}

/// People are round, and organizations have corners.
pub fn picture(contact: &Contact, size: f32) -> Avatar {
    let face = Avatar::new(contact.name.clone()).of(contact.id).size(px(size));
    if contact.is == Is::Organization { face.round(ORGANIZATION) } else { face }
}

/// The corners of what lies around a picture of that size.
fn corners(is: Is, size: f32) -> Pixels {
    px(match is {
        Is::Person => size / 2.,
        Is::Organization => size * ORGANIZATION,
    })
}

/// Where the picture of a contact is from, unless somebody at home chose it.
fn picture_from(contact: Uuid, cx: &App) -> Option<AnyElement> {
    let link = |words: String, open: Box<dyn Fn(&mut App)>| {
        Link::new("picture-from", words, move |_, _, cx| open(cx)).in_text().into_any_element()
    };
    let site = |address: &str| {
        let address = address.split_once("://").map_or(address, |(_, rest)| rest);
        address.split('/').next().unwrap_or_default().trim_start_matches("www.").to_owned()
    };
    Some(match picture_of_contact(contact, cx)?.from {
        PictureFrom::Chosen => return None,
        PictureFrom::Elsewhere { person } => {
            let (home, person) = OtherHomes::person(person, cx)?;
            let words = format!("Chosen by {} in {}", person.name, home.name);
            div().text_note(&cx.style()).child(words).into_any_element()
        }
        PictureFrom::Photo { photo } => link("From a photo".into(), Box::new(move |cx| show_photo(photo, cx))),
        PictureFrom::Page { address } => {
            link(format!("Found on {}", site(&address)), Box::new(move |cx| open_address(&address, cx)))
        }
        PictureFrom::Logo { site } => {
            let address = format!("https://{site}");
            link(format!("Logo from {site}"), Box::new(move |cx| open_address(&address, cx)))
        }
    })
}

fn add_button(is: Is) -> Button {
    let add = move |_: &ClickEvent, window: &mut Window, cx: &mut App| add(is, window, cx);
    Button::new("add-contact", ways::add_words(is)).primary().icon(Icon::Add).on_click(add)
}

/// Asks about a new one. Who can see it is in the same window.
pub fn add(is: Is, window: &mut Window, cx: &mut App) {
    ways::edit(Whose::Contact(Contact { is, audience: usually_seen_by(is), ..Contact::new() }), window, cx);
}

/// Such as `3 people`. `None` if they can be both.
pub fn how_many(number: usize, is: Option<Is>) -> String {
    match is {
        Some(Is::Person) => format!("{number} people"),
        Some(Is::Organization) => format!("{number} organizations"),
        None => format!("{number} people and organizations"),
    }
}

/// What they are called together, such as in the title of a dialog.
fn things(contacts: &[Contact]) -> String {
    match contacts {
        [one] => format!("“{}”", one.name),
        many => {
            let is = many.first().map(|first| first.is).filter(|is| many.iter().all(|one| one.is == *is));
            how_many(many.len(), is)
        }
    }
}

fn share_all(contacts: &[Contact], window: &mut Window, cx: &mut App) {
    let all = contacts.iter().map(|contact| (contact.id, contact.audience));
    share(ToShare::all(CONTACTS, all, things(contacts)), window, cx);
}

/// They are gone at once, and come back the way they were if somebody wants that.
fn delete(contacts: Vec<Contact>, cx: &mut App) {
    let what = match contacts.as_slice() {
        [one] => one.name.clone(),
        many => things(many),
    };
    let left = contacts.clone();
    let delete = async |session: Session, contact: Contact| session.remove_contact(contact.id).await;
    let answer = online(cx, each_of(Account::session(cx), left, delete));
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| {
            let (done, answer) = answer;
            if !done.is_empty() {
                let what = if done.len() == 1 { done[0].name.clone() } else { things(&done) };
                let save = async |session: Session, contact: Contact| session.save_contact(&contact).await;
                gone(format!("{what} deleted"), move |session| each(session, done, save), cx);
            }
            if let Err(error) = answer {
                did_not_work(&format!("Couldn't delete {what}."), &error, cx);
            }
        });
    })
    .detach();
}

/// What can be done with one of them, or with several, with a right click.
fn contact_menu(contacts: Vec<Contact>) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    move |event, window, cx| {
        cx.stop_propagation();
        let mut options = vec![
            Picked::from("Share").icon(Icon::Named("share")),
            Picked::from("Delete").icon(Icon::Delete).keys("Del").divided(),
        ];
        let one = match &contacts[..] {
            [one] => Some(one.clone()),
            _ => None,
        };
        if one.is_some() {
            options.insert(0, Picked::from("Edit").icon(Icon::Edit).keys("F2"));
        }
        let contacts = contacts.clone();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| match (index, &one) {
            (0, Some(one)) => ways::edit(Whose::Contact(one.clone()), window, cx),
            (0, None) | (1, Some(_)) => share_all(&contacts, window, cx),
            _ => delete(contacts.clone(), cx),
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
        let people = list_room(super::LIST, super::LIST_WIDTH, window, cx);
        self.has_both = people > 0. && f32::from(page_width(window, cx)) - people >= BOTH;
        // It says what can be done with those that somebody has chosen, beside the list or on it.
        let mut choices = self.choices(window, cx);
        let page = match self.all.ready() {
            None => {
                let waiting = self.all.show(cx, |_| div().into_any_element());
                screen(Toolbar::new(called(self.is)).inner(), div().p(px(24.)).child(waiting), cx).into_any_element()
            }
            Some(all) if !all.contacts.iter().any(|contact| contact.is == self.is) => {
                let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, words));
                let page =
                    div().size_full().max_w(px(620.)).mx_auto().p(px(24.)).children(trouble).child(self.none_yet(cx));
                screen(Toolbar::new(called(self.is)).inner(), page, cx).into_any_element()
            }
            Some(_) => {
                let shown = self.shown(cx);
                // A new or renamed one goes to its place. While somebody searches, nothing moves.
                let mut searched = DefaultHasher::new();
                self.search.read(cx).value().hash(&mut searched);
                self.order.set(searched.finish() as usize, 1, shown.iter().map(|contact| contact.id), window, cx);
                let is_open = self.is_open && self.chosen.is_empty() && self.selected(&shown).is_some();
                match self.has_both {
                    true => {
                        let list = self.list(&shown, false, cx);
                        let beside = self.beside(&shown, window, cx);
                        let beside = div().relative().size_full().child(beside).children(choices.take());
                        side("contacts", Edge::Left, LIST, list, cx).is_page().lay(beside, cx).into_any_element()
                    }
                    false if is_open => self.beside(&shown, window, cx),
                    false => self.list(&shown, true, cx),
                }
            }
        };
        div().relative().size_full().child(page).children(choices)
    }
}
