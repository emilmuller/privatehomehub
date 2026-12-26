//! The places on the left. Conversations can be dropped on them.

use gpui_kit::component::Selectable;

use super::*;
use crate::{labels, signs};

const INBOX: Place = Place::Inbox(Some(Kind::ForYou));

/// Does this with what somebody drops here.
fn takes(item: Stateful<Div>, change: Change, cx: &mut Context<MailPage>) -> Stateful<Div> {
    item.drag_over::<DraggedMail>(|this, _, _, cx| this.bg(cx.style().colors.accent.opacity(0.18))).on_drop(
        cx.listener(move |this, dragged: &DraggedMail, window, cx| {
            this.change(dragged.threads.clone(), change, window, cx);
        }),
    )
}

impl MailPage {
    pub(super) fn places(mailboxes: Vec<Mailbox>, window: &mut Window, cx: &mut Context<Self>) -> Side {
        let places = apart("mail-places", mailboxes, window, cx, |this, mailboxes, window, cx| {
            this.all_places(mailboxes, window, cx)
        });
        side("mail-places", Edge::Left, PLACES, places, cx)
    }

    fn all_places(&self, mailboxes: &[Mailbox], window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let post = self.post.read(cx);
        let (counts, drafts, scheduled) = (post.counts, post.open_drafts().count(), post.scheduled().len());
        let labels = post.labels.clone();
        let is_searching = !self.words(cx).is_empty();
        let number = |count: u32| Some(count).filter(|count| *count > 0).map(|count| count.to_string().into());
        let item = |place: Place, count: Option<SharedString>, cx: &mut Context<Self>| {
            let (name, icon) = (mail::place_name(place), signs::icon_of(place));
            let is_here = match (self.here, place) {
                (Here::In(Place::Inbox(_)), Place::Inbox(_)) => !is_searching,
                (here, place) => here == Here::In(place) && !is_searching,
            };
            let mailbox = self.mailbox;
            let item = self.place_item(name, side_icon(icon, cx), name, count, is_here, cx).on_click(cx.listener(
                move |this, _, window, cx| {
                    this.go_to(Here::In(place), mailbox, window, cx);
                },
            ));
            let taken = match place {
                Place::Inbox(_) => Change::Move(FolderRole::Inbox),
                Place::ToAnswer => Change::ToAnswer(true),
                Place::Flagged => Change::Flag(true),
                Place::Archive => Change::Move(FolderRole::Archive),
                Place::Spam => Change::Move(FolderRole::Spam),
                Place::Trash => Change::Move(FolderRole::Trash),
                _ => return item,
            };
            takes(item, taken, cx)
        };
        let of_writing = |here: Here, name: &'static str, icon: Icon, count: usize, cx: &mut Context<Self>| {
            let mailbox = self.mailbox;
            let is_here = self.here == here && !is_searching;
            self.place_item(name, side_icon(icon, cx), name, number(count as u32), is_here, cx)
                .on_click(cx.listener(move |this, _, window, cx| this.go_to(here, mailbox, window, cx)))
        };
        let snoozed = item(Place::Snoozed, None, cx)
            .drag_over::<DraggedMail>(|this, _, _, cx| this.bg(cx.style().colors.accent.opacity(0.18)))
            .on_drop(cx.listener(|this, dragged: &DraggedMail, window, cx| {
                this.ask_until(dragged.threads.clone(), window.mouse_position(), window, cx);
            }));
        // Most people have never set a reminder, and need no place for them.
        let shows_awaiting = counts.awaiting > 0 || self.here == Here::In(Place::Awaiting);
        let questions = self.assistant.read(cx).questions(cx);
        let is_here = self.here == Here::Assistant && !is_searching;
        let mailbox = self.mailbox;
        // Drawn a little larger than the icons below it, in the same room.
        let face = HomeAssistant::face("mail-assistant-face", px(20.), cx);
        let face = div().flex().flex_none().items_center().justify_center().size(px(16.)).child(face);
        let assistant = self
            .place_item("mail-assistant", face, HomeAssistant::name(cx), number(questions as u32), is_here, cx)
            .on_click(cx.listener(move |this, _, window, cx| this.go_to(Here::Assistant, mailbox, window, cx)));
        let main = [
            Some(assistant),
            Some(item(INBOX, number(counts.for_you), cx)),
            Some(item(Place::ToAnswer, number(counts.to_answer), cx)),
            shows_awaiting.then(|| item(Place::Awaiting, number(counts.awaiting), cx)),
            Some(item(Place::Flagged, None, cx)),
            Some(snoozed),
            Some(of_writing(Here::Drafts, "Drafts", Icon::Edit, drafts, cx)),
            (scheduled > 0 || self.here == Here::Scheduled)
                .then(|| of_writing(Here::Scheduled, "Scheduled", Icon::Named("hourglass"), scheduled, cx)),
            Some(item(Place::Sent, None, cx)),
            Some(item(Place::Archive, None, cx)),
            Some(item(Place::Spam, None, cx)),
            Some(item(Place::Trash, None, cx)),
        ];
        let mut rows: Vec<(Here, SharedString)> = vec![(Here::Assistant, HomeAssistant::name(cx).into())];
        let of_place = |place: Place| (Here::In(place), mail::place_name(place).into());
        rows.extend([INBOX, Place::ToAnswer].map(of_place));
        rows.extend(shows_awaiting.then(|| of_place(Place::Awaiting)));
        rows.extend([Place::Flagged, Place::Snoozed].map(of_place));
        rows.push((Here::Drafts, "Drafts".into()));
        rows.extend((scheduled > 0 || self.here == Here::Scheduled).then(|| (Here::Scheduled, "Scheduled".into())));
        rows.extend([Place::Sent, Place::Archive, Place::Spam, Place::Trash].map(of_place));
        rows.extend(labels.iter().map(|label| (Here::In(Place::Label(label.id)), label.name.clone().into())));
        let labels: Vec<_> = labels.iter().map(|label| self.label(label, is_searching, cx)).collect();
        let boxes: Vec<_> = mailboxes.iter().map(|mailbox| self.mailbox(mailbox, mailboxes.len() > 1, cx)).collect();
        // The folders of the one that is picked, or of the only one. Those that are labels are there already.
        let picked = match mailboxes {
            [only] => Some(only),
            _ => mailboxes.iter().find(|mailbox| Some(mailbox.id) == self.mailbox),
        };
        let folders = picked.map(|mailbox| {
            let own = mailbox.folders.iter().filter(|folder| folder.role.is_none() && folder.label.is_none());
            let own: Vec<&Folder> = own.collect();
            rows.extend(own.iter().map(|folder| (Here::In(Place::Folder(folder.id)), folder.name.clone().into())));
            let own = own.into_iter();
            own.map(|folder| self.folder(folder, is_searching, cx)).collect::<Vec<_>>()
        });
        let folders = folders.filter(|folders| !folders.is_empty());
        let add = side_item("add-mailbox", Icon::Add, "Add mailbox", None, false, cx)
            .on_click(|_, window, cx| add_mailbox(window, cx));
        let new_label = Button::icon_only("new-label", Icon::Add, "New label")
            .small()
            .on_click(|_, window, cx| labels::make_label(|_, _, _| {}, window, cx));
        let labels_heading = div()
            .flex()
            .flex_none()
            .items_end()
            .justify_between()
            .pr(px(4.))
            .child(side_heading("Labels", cx))
            .child(new_label);
        let is_settings = matches!(self.here, Here::Settings(_));
        let mailbox = self.mailbox;
        let tools = Tools::new()
            .tool(Button::icon_only("mail-settings", Icon::Settings, "Mail settings").selected(is_settings).on_click(
                cx.listener(move |this, _, window, cx| {
                    this.go_to(Here::Settings(Topic::Rules), mailbox, window, cx);
                }),
            ))
            .tool(
                Button::icon_only("write", Icon::Compose, "New email")
                    .on_click(cx.listener(|this, _, window, cx| this.write_new(window, cx))),
            );
        // All parts of the inbox are one place here.
        let here = match self.here {
            Here::In(Place::Inbox(_)) => Here::In(INBOX),
            here => here,
        };
        let on_key = cx.listener(Self::on_place_key);
        let on_key = move |key: ListKey<Here>, window: &mut Window, cx: &mut App| on_key(&key, window, cx);
        let places = div().size_full().flex().flex_col().child(side_title(MAIL.name, tools, window, cx)).child(
            self.places
                .over(div(), rows, Some(&here).filter(|_| !is_searching), on_key, cx)
                .id("mail-places")
                .track_scroll(self.places.scroll())
                .flex_1()
                .min_h_0()
                .scrolls()
                .px(px(6.))
                .pb(px(8.))
                .flex()
                .flex_col()
                .gap(px(1.))
                .children(main.into_iter().flatten())
                .child(labels_heading)
                .children(labels)
                .child(
                    smooth("folders")
                        .in_gap(px(1.))
                        .children(folders.map(|folders| div().child(side_heading("Folders", cx)).children(folders))),
                )
                .child(side_heading(if mailboxes.len() > 1 { "Mailboxes" } else { "Mailbox" }, cx))
                .children(boxes)
                .child(add),
        );
        places.into_any_element()
    }

    /// One of the places, which are gone through with the arrow keys.
    fn place_item(
        &self,
        id: impl Into<ElementId>,
        front: impl IntoElement,
        name: impl Into<SharedString>,
        count: Option<SharedString>,
        is_here: bool,
        cx: &App,
    ) -> Stateful<Div> {
        self.places.item_with(id, front, name, count, is_here, cx)
    }

    fn on_place_key(&mut self, key: &ListKey<Here>, window: &mut Window, cx: &mut Context<Self>) {
        let label = |here: &Here, cx: &App| match here {
            Here::In(Place::Label(id)) => self.post.read(cx).label(*id).cloned(),
            _ => None,
        };
        match key {
            ListKey::Select(here) => self.look_at(*here, self.mailbox, window, cx),
            // On to its conversations.
            ListKey::Open(_) | ListKey::Unfold(_) => self.keys.focus(window, cx),
            ListKey::Rename(here) => {
                if let Some(label) = label(here, cx) {
                    labels::change_label(label, window, cx);
                }
            }
            ListKey::Delete(here) => {
                if let Some(label) = label(here, cx) {
                    labels::remove_label(&label, window, cx);
                }
            }
            ListKey::Fold(_) | ListKey::Close => {}
        }
        cx.notify();
    }

    fn label(&self, label: &Label, is_searching: bool, cx: &mut Context<Self>) -> AnyElement {
        let place = Here::In(Place::Label(label.id));
        let count = Some(label.unread).filter(|count| *count > 0).map(|count| count.to_string().into());
        let mailbox = self.mailbox;
        let is_here = self.here == place && !is_searching;
        let front = labels::sign(label, cx);
        let item = self
            .place_item(label.id, front, label.name.clone(), count, is_here, cx)
            .on_click(cx.listener(move |this, _, window, cx| this.go_to(place, mailbox, window, cx)));
        let known = label.clone();
        takes(item, Change::Label { label: label.id, on: true }, cx)
            .right_click_menu(move |_, _| {
                let known = known.clone();
                let options = vec![Picked::from("Edit").icon(Icon::Edit), Picked::from("Delete").icon(Icon::Delete)];
                let run = move |index: usize, window: &mut Window, cx: &mut App| match index {
                    0 => labels::change_label(known.clone(), window, cx),
                    _ => labels::remove_label(&known, window, cx),
                };
                (options, run)
            })
            .into_any_element()
    }

    fn folder(&self, folder: &Folder, is_searching: bool, cx: &mut Context<Self>) -> AnyElement {
        let place = Here::In(Place::Folder(folder.id));
        let count = Some(folder.unread).filter(|count| *count > 0).map(|count| count.to_string().into());
        let mailbox = self.mailbox;
        let is_here = self.here == place && !is_searching;
        let icon = side_icon(Icon::Folder, cx);
        let item = self
            .place_item(folder.id, icon, folder.name.clone(), count, is_here, cx)
            .on_click(cx.listener(move |this, _, window, cx| this.go_to(place, mailbox, window, cx)));
        takes(item, Change::MoveTo(folder.id), cx).into_any_element()
    }

    /// A click on one of several shows only its mail, and another click everything again.
    fn mailbox(&self, mailbox: &Mailbox, is_one_of_many: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let is_here = is_one_of_many && self.mailbox == Some(mailbox.id);
        let id = mailbox.id;
        let state = match &mailbox.state {
            MailboxState::Current => None,
            MailboxState::Fetching { done, all } => {
                let share = if *all == 0 { 0. } else { *done as f32 / *all as f32 };
                Some(share_ring(share, px(14.), c.accent).into_any_element())
            }
            MailboxState::SignIn { .. } | MailboxState::Trouble { .. } => {
                Some(Icon::Warning.size(px(14.)).text_color(c.waiting_text).into_any_element())
            }
        };
        let front = div().flex_none().child(service_tile(&mailbox.service, px(16.), cx));
        let look = Button::icon_only(("mailbox", id.as_u64_pair().1), Icon::More, "Mailbox settings").on_click(
            move |_, window, cx| {
                cx.stop_propagation();
                look_at_mailbox(id, window, cx);
            },
        );
        side_item_with(id, front, mailbox.address.clone(), None, is_here, cx)
            .pr(px(2.))
            .children(state)
            .child(look)
            .on_click(cx.listener(move |this, _, window, cx| {
                if !is_one_of_many {
                    return look_at_mailbox(id, window, cx);
                }
                let mailbox = (this.mailbox != Some(id)).then_some(id);
                // Its folders are not in the others.
                let here = match this.here {
                    Here::In(Place::Folder(_)) => Here::In(Place::Inbox(Some(Kind::ForYou))),
                    here => here,
                };
                this.go_to(here, mailbox, window, cx);
            }))
            .into_any_element()
    }
}
