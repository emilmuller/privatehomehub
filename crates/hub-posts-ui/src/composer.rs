//! Where somebody writes a post or a note: words, photos, and who sees it, or how long it stays. One can become the other
//! while it is written, so nobody has to begin again because it belongs on the wall.

use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, ClipboardEntry, ClipboardItem, Context, Entity, EventEmitter, ExternalPaths, FocusHandle,
    Focusable, Pixels, Role, SharedString, Subscription, Window, black, div, px, white,
};
use hub_app::{
    Account, AskHub, DraggedFiles, ForOthers, ask_files, failure, half_written, keep_half_written, online, seen_by,
    seen_by_icon,
    tint::{Tint, swatches},
    visible_to_others,
};
use hub_client::{
    Source,
    protocol::{
        Audience, ChangeNote, ChangePost, LONGEST_NOTE, LONGEST_POST, MOST_IN_A_POST, NoteStays, Post, WallPhoto,
        access::Reach,
    },
};
use hub_files_ui::{AttachFrom, Shelf, Shot, attach_menu, choose_photos};
use hub_ui::{
    ActiveStyle, Asked, Avatar, Button, Card, EmojiPicker, Icon, Kind, Picked, PickedEmoji, Reachable, Segmented,
    StyledText, close_dialog, dialog_buttons, flyout, go_on_with, motion::Appears, open_dialog, page_width, region,
    smooth, well, wide,
};
use hub_views::{
    notes::{Ends, about_private_photos},
    who::homes_that_see,
};
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::{
    audience::Friends,
    ends,
    notes::Notes,
    outbox::{self, Draft, Load, Look, NewLook, bring_all, ids, only_home},
    widget::new_note,
};

const FACE: Pixels = px(42.);
const TILE: Pixels = px(84.);
/// Below this, who sees a post gets a line of its own.
const NARROW: f32 = 560.;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    Post,
    Note,
}

/// Where it is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// At the top of the page.
    Page,
    /// In a window of its own, only for a note.
    Alone,
    /// In a widget, only for a note of a few words. This many lines have room.
    Widget(usize),
    /// In a dialog, where somebody edits what is there already.
    Dialog,
}

impl Place {
    /// Where the words wait that somebody has begun to write.
    fn begun(self) -> Option<&'static str> {
        match self {
            Self::Page => Some("post"),
            // Whoever needs more room than a widget has goes on in a window.
            Self::Alone | Self::Widget(_) => Some("note"),
            Self::Dialog => None,
        }
    }
}

pub struct Composer {
    what: What,
    place: Place,
    text: Entity<TextareaState>,
    /// On the page it is one line until somebody goes there, so that what others wrote comes first.
    is_open: bool,
    focus: FocusHandle,
    shots: Vec<Shot>,
    /// Who will see a post.
    reach: Reach,
    /// The color of a note, if somebody chose one.
    color: Option<String>,
    /// How long a note stays, if somebody said so.
    stays: Option<NoteStays>,
    friends: Entity<Friends>,
    notes: Entity<Notes>,
    shelf: Shelf,
    /// Made when somebody wants one.
    emoji: Option<(Entity<EmojiPicker>, Subscription)>,
    /// Counts the times that files were handed in and are still being looked at.
    looking: usize,
    /// The post that somebody changes here, in a dialog.
    changes: Option<Post>,
    /// The photos of a changed post that are still on their way.
    saving: Option<Load>,
    trouble: Option<SharedString>,
    _typing: Subscription,
    _leaving: Option<Subscription>,
}

/// Somebody wrote a post, and nothing of it is left here.
pub struct Wrote(pub Draft);

impl EventEmitter<Wrote> for Composer {}

/// Somebody goes on in a window, where the words are already.
pub struct GoesOn;

impl EventEmitter<GoesOn> for Composer {}

impl Composer {
    /// For the top of the page.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self::at(Place::Page, What::Post, window, cx);
        this.is_open = false;
        this._leaving = Some(cx.on_focus_out(&this.focus, window, |this, _, window, cx| {
            // Somebody who chooses a photo in another window comes back.
            if window.is_window_active() && !this.is_busy(cx) {
                this.is_open = false;
                this.turn_to(What::Post, window, cx);
            }
        }));
        this
    }

    /// For a window of its own.
    pub fn for_note(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::at(Place::Alone, What::Note, window, cx)
    }

    /// For a widget where this many lines have room.
    pub fn for_widget(lines: usize, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::at(Place::Widget(lines), What::Note, window, cx)
    }

    fn at(place: Place, what: What, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let asks = if let Place::Widget(_) = place { "New note".into() } else { Self::asks(what, cx) };
        let (least, most) = match place {
            Place::Widget(lines) => (1, lines),
            Place::Page => (1, 16),
            Place::Alone | Place::Dialog => (2, 16),
        };
        let text = cx.new(|cx| {
            let mut text = TextareaState::new(window, cx).auto_grow(least, most).placeholder(asks);
            let begun = place.begun().and_then(|begun| half_written(begun, cx));
            go_on_with(begun.unwrap_or_default(), &mut text, window, cx);
            text
        });
        let typing = cx.subscribe_in(&text, window, |this, _, event, window, cx| match event {
            // Enter begins a new line here, because people write more than one.
            InputEvent::PressEnter { secondary: true, .. } => this.done(window, cx),
            InputEvent::Change => {
                this.trouble = None;
                // From here on it keeps its color, also if somebody else adds one like it.
                if this.what == What::Note && !this.is_empty(cx) {
                    this.color = Some(this.paper(cx));
                }
                this.keep(cx);
                cx.notify();
            }
            InputEvent::Focus => {
                this.is_open = true;
                cx.notify();
            }
            _ => cx.notify(),
        });
        let friends = Friends::of(cx);
        cx.observe(&friends, |_, _, cx| cx.notify()).detach();
        let notes = Notes::of(cx);
        cx.observe(&notes, |_, _, cx| cx.notify()).detach();
        Self {
            what,
            place,
            text,
            is_open: true,
            focus: cx.focus_handle(),
            shots: Vec::new(),
            reach: only_home(),
            color: None,
            stays: None,
            friends,
            notes,
            shelf: Shelf::new(cx),
            emoji: None,
            looking: 0,
            changes: None,
            saving: None,
            trouble: None,
            _typing: typing,
            _leaving: None,
        }
    }

    fn asks(what: What, cx: &App) -> String {
        let name = &cx.global::<Account>().me.person.name;
        let first = name.split_whitespace().next().unwrap_or(name);
        match what {
            What::Post => format!("What's new, {first}?"),
            What::Note => "Write a note for everyone at home".into(),
        }
    }

    /// Asks what a post or a note should be from now on, in a dialog.
    pub fn change(post: Post, window: &mut Window, cx: &mut App) {
        let (what, title) = match post.note {
            Some(_) => (What::Note, "Edit note"),
            None => (What::Post, "Edit post"),
        };
        let make = move |window: &mut Window, cx: &mut App| {
            let composer = cx.new(|cx| {
                let mut this = Self::at(Place::Dialog, what, window, cx);
                this.shots = post.photos.iter().cloned().map(Shot::Hub).collect();
                this.reach = Reach { homes: post.homes.clone(), ..Reach::at_home(post.audience) };
                this.color = post.note.as_ref().map(|note| note.color.clone());
                this.set_words(post.text.clone(), window, cx);
                this.changes = Some(post);
                this
            });
            let focus = composer.focus_handle(cx);
            Asked::focused(composer, focus)
        };
        open_dialog(title, px(600.), make, window, cx);
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.text.update(cx, |text, cx| text.focus(window, cx));
    }

    pub fn is_empty(&self, cx: &App) -> bool {
        self.shots.is_empty() && self.text.read(cx).value().trim().is_empty()
    }

    /// Makes a note of a post, or the other way round. The words and the photos stay.
    pub fn turn_into(&mut self, what: What, window: &mut Window, cx: &mut Context<Self>) {
        self.turn_to(what, window, cx);
        self.focus(window, cx);
    }

    fn turn_to(&mut self, what: What, window: &mut Window, cx: &mut Context<Self>) {
        if self.what != what {
            self.what = what;
            self.trouble = None;
            let asks = Self::asks(what, cx);
            self.text.update(cx, |text, cx| text.set_placeholder(asks, window, cx));
        }
        cx.notify();
    }

    /// Whether there is something in it that somebody still has to see.
    fn is_busy(&self, cx: &App) -> bool {
        !self.is_empty(cx) || self.looking > 0 || self.trouble.is_some()
    }

    fn set_words(&self, words: String, window: &mut Window, cx: &mut Context<Self>) {
        self.text.update(cx, |text, cx| {
            text.set_value("", window, cx);
            // Unlike a value that is set, this leaves the cursor at the end.
            text.insert(words, window, cx);
        });
    }

    /// Lets somebody go on with what they wrote.
    pub fn fill(&mut self, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        self.set_words(draft.text, window, cx);
        (self.shots, self.reach) = (draft.shots, draft.reach);
        let what = if draft.note.is_some() { What::Note } else { What::Post };
        (self.color, self.stays) = draft.note.map(|note| (note.color, note.stays)).unzip();
        self.keep(cx);
        self.turn_into(what, window, cx);
    }

    /// Whoever comes back later finds what they have begun to write.
    fn keep(&self, cx: &mut Context<Self>) {
        if let Some(place) = self.place.begun() {
            let text = self.text.read(cx).value();
            keep_half_written(place, text, cx);
        }
    }

    /// The color of the note, as it will be on the wall.
    fn paper(&self, cx: &App) -> String {
        self.color.clone().unwrap_or_else(|| self.notes.read(cx).free_paper())
    }

    /// How long the note stays, as things are now.
    fn ends(&self, cx: &App) -> Ends {
        let has_assistant = self.notes.read(cx).has_assistant();
        match (&self.stays, self.changes.as_ref().and_then(|post| post.note.as_ref())) {
            (Some(stays), _) => Ends::of(*stays, has_assistant),
            (None, Some(note)) => Ends::of_note(note),
            (None, None) => Ends::of(NoteStays::Automatically, has_assistant),
        }
    }

    fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_empty(cx) || self.looking > 0 || self.saving.is_some() {
            return;
        }
        let text = self.text.read(cx).value().trim().to_owned();
        let (length, longest) = (text.chars().count(), self.longest());
        if length > longest {
            self.trouble = Some(format!("This is {} characters over the limit.", length - longest).into());
            return cx.notify();
        }
        if let Some(post) = &self.changes {
            return self.save(post.id, text, window, cx);
        }
        let note = (self.what == What::Note)
            .then(|| NewLook { color: self.paper(cx), stays: self.stays.take().unwrap_or_default() });
        self.text.update(cx, |field, cx| field.set_value("", window, cx));
        self.keep(cx);
        self.color = None;
        // Those that somebody chose for a post are not for a note.
        let reach = std::mem::replace(&mut self.reach, only_home());
        let reach = if note.is_some() { only_home() } else { reach };
        let shots = std::mem::take(&mut self.shots);
        let draft = Draft { id: Uuid::now_v7(), text, shots, reach, note, is_settled: false };
        self.trouble = None;
        cx.emit(Wrote(draft));
        cx.notify();
    }

    fn longest(&self) -> usize {
        match self.what {
            What::Post => LONGEST_POST,
            What::Note => LONGEST_NOTE,
        }
    }

    /// Other homes see what somebody writes into a post right away, so the assistant looks at that as well.
    fn look(&self, text: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<Look> {
        let was = self.changes.as_ref()?;
        let is_same = was.text == text && was.photos.iter().map(|photo| photo.id).eq(self.shots.iter().map(Shot::id));
        if self.what == What::Note || is_same && self.reach.homes.iter().all(|home| was.homes.contains(home)) {
            return None;
        }
        outbox::look(text, &self.shots, &self.reach, false, window.window_handle(), cx)
    }

    fn save(&mut self, post: Uuid, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let (load, all) = bring_all(&self.shots, |this: &mut Self| Some(&mut this.shots), cx);
        self.saving = Some(load);
        self.trouble = None;
        cx.spawn_in(window, async move |this, cx| {
            let answer = match all.await {
                Ok(()) => {
                    if let Some(look) = this.update_in(cx, |this, window, cx| this.look(&text, window, cx))? {
                        let settled = look.await.ok();
                        let goes_on = this.update(cx, |this, cx| {
                            let goes_on = settled.is_some();
                            match settled {
                                Some(settled) => this.reach = settled.reach,
                                None => this.saving = None,
                            }
                            cx.notify();
                            goes_on
                        })?;
                        if !goes_on {
                            return Ok(());
                        }
                    }
                    let asked = this.update(cx, |this, cx| {
                        let (text, photos, session) = (Some(text), Some(ids(&this.shots)), Account::session(cx));
                        match this.what {
                            What::Post => {
                                let Reach { audience, homes, .. } = this.reach.clone();
                                let (audience, homes) = (Some(audience), Some(homes));
                                let change = ChangePost { text, audience, photos, homes };
                                online(cx, async move { session.change_post(post, &change).await })
                            }
                            What::Note => {
                                let change = ChangeNote { text, photos, color: this.color.clone(), stays: this.stays };
                                online(cx, async move { session.change_note(post, &change).await })
                            }
                        }
                    })?;
                    asked.await
                }
                Err(error) => Err(error),
            };
            this.update_in(cx, |this, window, cx| {
                this.saving = None;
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

    // Photos

    fn take(&mut self, new: Vec<Shot>, cx: &mut Context<Self>) {
        for shot in new {
            if self.shots.iter().all(|other| other.id() != shot.id()) {
                self.shots.push(shot);
            }
        }
        let over = self.shots.len().saturating_sub(MOST_IN_A_POST);
        self.trouble = (over > 0).then(|| {
            self.shots.truncate(MOST_IN_A_POST);
            format!("You can add up to {MOST_IN_A_POST} photos. To share more, create an album.").into()
        });
        cx.notify();
    }

    /// Photos and videos of this computer, also in folders. Anything else is left out.
    pub fn add(&mut self, sources: Vec<Source>, window: &mut Window, cx: &mut Context<Self>) {
        if sources.is_empty() {
            return;
        }
        self.looking += 1;
        let looked = Shot::from_here(sources, cx);
        cx.spawn_in(window, async move |this, cx| {
            let shots = looked.await;
            this.update_in(cx, |this, window, cx| {
                this.looking -= 1;
                if shots.is_empty() {
                    this.trouble = Some("You can only add photos and videos.".into());
                    return cx.notify();
                }
                this.take(shots, cx);
                this.focus(window, cx);
            })
        })
        .detach();
        cx.notify();
    }

    /// Photos of the hub that somebody dropped here.
    pub fn add_dragged(&mut self, files: &DraggedFiles, window: &mut Window, cx: &mut Context<Self>) {
        let (session, ids) = (Account::session(cx), files.ids.clone());
        self.looking += 1;
        cx.ask_in(
            window,
            async move {
                let mut photos = Vec::new();
                for &id in ids.iter() {
                    photos.extend(WallPhoto::of(&session.file(id).await?));
                }
                Ok(photos)
            },
            |this, answer, window, cx| {
                this.looking -= 1;
                match answer {
                    Ok(photos) if photos.is_empty() => {
                        this.trouble = Some("You can only add photos and videos.".into());
                    }
                    Ok(photos) => this.take(photos.into_iter().map(Shot::Hub).collect(), cx),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                this.focus(window, cx);
                cx.notify();
            },
        )
        .detach();
        cx.notify();
    }

    fn choose_from_hub(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen: Vec<WallPhoto> = self
            .shots
            .iter()
            .filter_map(|shot| match shot {
                Shot::Hub(photo) => Some(photo.clone()),
                Shot::Here(_) => None,
            })
            .collect();
        let this = cx.weak_entity();
        let done = move |photos: Vec<WallPhoto>, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.shots
                    .retain(|shot| matches!(shot, Shot::Here(_)) || photos.iter().any(|photo| photo.id == shot.id()));
                this.take(photos.into_iter().map(Shot::Hub).collect(), cx);
            });
        };
        choose_photos("Choose photos", chosen, done, window, cx);
    }

    fn choose_from_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = ask_files("Choose photos and videos", None, window);
        cx.spawn_in(window, async move |this, cx| {
            let sources = chosen.await.into_iter().map(Source::File).collect();
            let _ = this.update_in(cx, |this, window, cx| this.add(sources, window, cx));
        })
        .detach();
    }

    fn paste(&mut self, item: &ClipboardItem, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let sources = item.entries().iter().flat_map(|entry| match entry {
            ClipboardEntry::Image(image) => {
                let ending = image.format.mime_type().rsplit('/').next().unwrap_or("png");
                vec![Source::Memory { name: format!("Picture.{ending}"), content: image.bytes.clone().into() }]
            }
            ClipboardEntry::ExternalPaths(paths) => paths.paths().iter().cloned().map(Source::File).collect(),
            _ => Vec::new(),
        });
        let sources: Vec<Source> = sources.collect();
        let is_found = !sources.is_empty();
        self.add(sources, window, cx);
        is_found
    }

    // Drawing

    fn tile(&self, shot: &Shot, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let id = shot.id();
        let radius = px(8.);
        div()
            .id(id)
            .group("tile")
            .relative()
            .flex_none()
            .size(TILE)
            .rounded(radius)
            .overflow_hidden()
            .bg(cx.style().colors.subtle_hover)
            .child(self.shelf.shot(shot, false, radius, window, cx))
            .when(shot.is_video(), |this| {
                let icon = Icon::Play.size(px(14.)).plain().text_color(white());
                this.child(div().absolute().left(px(7.)).bottom(px(7.)).child(icon))
            })
            .child(
                div()
                    .id("leave-out")
                    .role(Role::Button)
                    .aria_label("Remove")
                    .absolute()
                    .top(px(5.))
                    .right(px(5.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(22.))
                    .rounded_full()
                    .bg(black().opacity(0.55))
                    .hover(|this| this.bg(black().opacity(0.8)))
                    .reachable(cx)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.shots.retain(|shot| shot.id() != id);
                        cx.notify();
                    }))
                    .child(Icon::Close.size(px(12.)).plain().text_color(white())),
            )
            .into_any_element()
    }

    fn offer_emoji(&mut self, is_open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.emoji = is_open.then(|| {
            let picker = cx.new(|cx| EmojiPicker::new(window, cx));
            let picked = cx.subscribe_in(&picker, window, |this, _, PickedEmoji(emoji), window, cx| {
                this.text.update(cx, |text, cx| text.insert(*emoji, window, cx));
                cx.notify();
            });
            (picker, picked)
        });
        cx.notify();
    }

    fn tools(&self, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.weak_entity();
        let add = Button::new("add-photos", "Photos").icon(Icon::Photos);
        let photos = attach_menu("photos", add, Anchor::TopLeft, move |from, window, cx| {
            let _ = this.update(cx, |this, cx| match from {
                AttachFrom::Photos => this.choose_from_hub(window, cx),
                AttachFrom::ThisComputer => this.choose_from_here(window, cx),
            });
        });
        let picker = self.emoji.as_ref().map(|(picker, _)| picker.clone());
        let emoji = flyout(
            "emoji",
            Button::icon_only("emoji-button", Icon::Named("react"), "Emoji"),
            Anchor::TopCenter,
            move |_, _| div().children(picker.clone()),
        )
        .open(self.emoji.is_some())
        .on_open_change(cx.listener(|this, is_open: &bool, window, cx| this.offer_emoji(*is_open, window, cx)));
        div().flex().flex_none().items_center().gap(px(4.)).child(photos).child(emoji).into_any_element()
    }

    /// Whether it is a post or a note, and next to that who will see the post, or the color of the note.
    fn head(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let kinds = (self.place == Place::Page).then(|| {
            let this = cx.weak_entity();
            let pick = move |index: usize, window: &mut Window, cx: &mut App| {
                let what = if index == 0 { What::Post } else { What::Note };
                let _ = this.update(cx, |this, cx| this.turn_into(what, window, cx));
            };
            let kinds = Segmented::new("what", &["Post", "Note"], usize::from(self.what == What::Note), pick);
            kinds.notes(["For your home, a group or connected homes", "On the wall, for everyone at home"])
        });
        let aside = match self.what {
            What::Post => self.audience(cx),
            What::Note => {
                let this = cx.weak_entity();
                let pick = move |color: String, _: &mut Window, cx: &mut App| {
                    let _ = this.update(cx, |this, cx| {
                        this.color = Some(color);
                        cx.notify();
                    });
                };
                swatches(&self.paper(cx), pick, cx).small().into_any_element()
            }
        };
        let is_narrow = page_width(window, cx) < wide(NARROW) && self.place == Place::Page;
        div()
            .flex()
            .gap(px(10.))
            .when(is_narrow, |this| this.flex_col().items_start())
            .when(!is_narrow, |this| this.items_center())
            .children(kinds)
            .when(!is_narrow && self.place == Place::Page, |this| this.child(div().flex_1()))
            .child(div().min_w_0().child(aside))
            .into_any_element()
    }

    /// Who will see it: everyone at home or a group, and other homes if somebody chooses them too. It is one button, however
    /// much there is to choose from, so that the line stays one.
    fn audience(&self, cx: &mut Context<Self>) -> AnyElement {
        let Reach { audience, homes: chosen, .. } = &self.reach;
        let friends = self.friends.read(cx);
        let (names, here) = (friends.names(chosen), seen_by(*audience, cx));
        let (words, icon) = match names.is_empty() {
            true => (here, seen_by_icon(*audience)),
            false => {
                let group = (*audience != Audience::Home).then_some(&*here);
                (homes_that_see(group, &names).into(), Icon::Named("homes"))
            }
        };
        let button = Button::new("who-sees-it", words).icon(icon).opens_menu();
        let (ids, homes): (Vec<_>, Vec<_>) = friends
            .connected()
            .map(|home| {
                let one = Picked::from(home.name.clone()).icon(Icon::Named("homes")).chosen(chosen.contains(&home.id));
                (home.id, one.note("Everyone there can see the text and photos."))
            })
            .unzip();
        let this = cx.weak_entity();
        let menu = visible_to_others("audience", button, *audience, homes, cx, move |whom, _, cx| {
            let _ = this.update(cx, |this, cx| {
                let homes = &mut this.reach.homes;
                match whom {
                    ForOthers::AtHome(audience) => this.reach.audience = audience,
                    ForOthers::OtherHome(index) => match homes.iter().position(|home| *home == ids[index]) {
                        Some(at) => drop(homes.remove(at)),
                        None => homes.push(ids[index]),
                    },
                }
                cx.notify();
            });
        });
        let words = div().flex_none().text_caption(&cx.style()).child("Visible to");
        div().flex().items_center().gap(px(8.)).child(words).child(div().min_w_0().child(menu)).into_any_element()
    }

    /// When the note is removed from the wall.
    fn end(&self, cx: &mut Context<Self>) -> AnyElement {
        let has_assistant = self.notes.read(cx).has_assistant();
        let ends = self.ends(cx);
        let this = cx.weak_entity();
        let pick = move |stays: NoteStays, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.stays = Some(stays);
                cx.notify();
            });
        };
        let button = Button::new("ends", ends.in_words(&ZonedDateTime::now(), region()))
            .icon(Icon::Named(ends.icon()))
            .opens_menu();
        ends::menu(button, ends, has_assistant, pick).into_any_element()
    }

    /// All of a widget as an empty note, and a way to the window with everything else there is to choose.
    fn in_widget(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let tint = Tint::of(&self.paper(cx), &style);
        let text = Textarea::new(&self.text).appearance(false).bordered(false).aria_label("New note");
        let text = text.px(px(0.)).py(px(0.)).text_reading(&style).text_color(tint.text);
        let more = Button::icon_only("apart", Icon::Apart, "Open in new window").small().kind(Kind::Subtle);
        let more = more.on_click(cx.listener(|_, _, _, cx| {
            cx.stop_propagation();
            new_note(cx);
            cx.emit(GoesOn);
        }));
        let done = Button::new("post", "Add note").primary().small();
        let done =
            done.needs(self.is_empty(cx).then_some("Write something")).on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.done(window, cx);
            }));
        let foot = div().flex().flex_none().items_center().gap(px(6.)).child(more).child(div().flex_1()).child(done);
        let trouble = self
            .trouble
            .clone()
            .map(|words| div().flex_none().text_caption(&style).text_color(style.colors.critical).child(words));
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(14.))
            .pt(px(16.))
            .pb(px(12.))
            .bg(tint.soft)
            .child(
                div()
                    .id("words")
                    .flex_1()
                    // The field keeps 10 px free beside the words, which begin where those of a note do.
                    .mx(px(-6.))
                    .min_h_0()
                    .overflow_hidden()
                    .cursor_text()
                    .on_click(cx.listener(|this, _, window, cx| this.focus(window, cx)))
                    .child(text),
            )
            .children(trouble)
            .child(foot)
            .into_any_element()
    }

    /// What somebody should know before others see it.
    fn note(&self) -> Option<String> {
        let private = self.shots.iter().filter(|shot| shot.is_private()).count();
        about_private_photos(private, self.shots.len(), self.what == What::Note, self.reach == only_home())
    }
}

impl Focusable for Composer {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.text.focus_handle(cx)
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Place::Widget(_) = self.place {
            return self.in_widget(cx);
        }
        let style = cx.style();
        let c = &style.colors;
        let (is_note, is_dialog) = (self.what == What::Note, self.place == Place::Dialog);
        let me = cx.global::<Account>().me.person.clone();
        let shots = self.shots.clone();
        let tiles: Vec<AnyElement> = shots.iter().map(|shot| self.tile(shot, window, cx)).collect();
        let this = cx.weak_entity();
        let text = Textarea::new(&self.text)
            .appearance(false)
            .bordered(false)
            .aria_label(if is_note { "New note" } else { "New post" })
            .on_paste(move |item, window, cx| this.update(cx, |this, cx| this.paste(item, window, cx)).unwrap_or(false))
            .text_reading(&style);
        let is_focused = self.text.focus_handle(cx).is_focused(window);
        let done = match (is_dialog, is_note) {
            (true, _) => Button::new("save", "Save").primary().busy(self.saving.is_some()),
            (false, true) => Button::new("post", "Add note").primary(),
            (false, false) => Button::new("post", "Post").primary(),
        };
        let is_empty = self.is_empty(cx).then_some("Write something or add a photo");
        let done = done
            .disabled(self.looking > 0)
            .needs(is_empty)
            .on_click(cx.listener(|this, _, window, cx| this.done(window, cx)));
        let (done, buttons) = match is_dialog {
            true => {
                let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
                (None, Some(div().pt(px(8.)).child(dialog_buttons(done, cancel, None, cx))))
            }
            false => (Some(done), None),
        };
        let ends = is_note.then(|| self.end(cx));
        let foot = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .pt(px(12.))
            .child(self.tools(cx))
            // Both go to the next line together if there is no room.
            .child(div().flex().items_center().gap(px(8.)).ml_auto().children(ends).children(done));
        let note = self.note().map(|words| {
            let icon = Icon::Lock.size(px(14.)).flex_none().text_color(c.text_secondary);
            div().flex().gap(px(8.)).pt(px(12.)).child(icon).child(div().text_caption(&style).child(words))
        });
        let trouble = self
            .trouble
            .clone()
            .map(|words| div().pt(px(12.)).text_caption(&style).text_color(c.critical).child(words));
        let glow = c.selected;
        // On the page, the words come first, so that they stay where they are when the rest comes.
        let is_page = self.place == Place::Page;
        let (above, head) = match is_page {
            true => (None, Some(div().pt(px(12.)).child(self.head(window, cx)))),
            false => (Some(self.head(window, cx)), None),
        };
        let is_open = self.is_open || self.is_busy(cx);
        let all = div()
            .id("composer")
            .track_focus(&self.focus)
            .when(is_page, |this| {
                // A menu that was opened from here has the keyboard itself, so a click into it isn't meant.
                this.on_mouse_down_out(cx.listener(|this, _, window, cx| {
                    if this.text.focus_handle(cx).is_focused(window) && !this.is_busy(cx) {
                        window.blur(cx);
                    }
                }))
            })
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .drag_over::<ExternalPaths>(move |this, _, _, _| this.bg(glow))
            .drag_over::<DraggedFiles>(move |this, _, _, _| this.bg(glow))
            .on_drop(cx.listener(|this, files: &DraggedFiles, window, cx| this.add_dragged(files, window, cx)))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.add(paths.paths().iter().cloned().map(Source::File).collect(), window, cx);
            }))
            .children(above)
            .child(
                div()
                    .flex()
                    .gap(px(12.))
                    .when(!is_page, |this| this.pt(px(12.)))
                    .when(is_page, |this| {
                        this.child(div().flex_none().child(Avatar::new(me.name.clone()).of(me.id).size(FACE)))
                    })
                    .child(
                        div()
                            .id("words")
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .rounded(px(14.))
                            .child(well(px(14.), f32::from(is_focused)))
                            .cursor_text()
                            .on_click(cx.listener(|this, _, window, cx| this.focus(window, cx)))
                            .flex()
                            .flex_col()
                            .justify_center()
                            .child(div().relative().px(px(4.)).py(px(3.)).child(text)),
                    ),
            )
            .child(smooth("shots").children((!tiles.is_empty() || self.looking > 0).then(|| {
                let looks = (self.looking > 0).then(|| {
                    let ring = hub_ui::progress_ring("looking", px(22.), cx);
                    div().flex().flex_none().size(TILE).items_center().justify_center().child(ring)
                });
                div().flex().flex_wrap().gap(px(8.)).pt(px(12.)).children(tiles).children(looks)
            })))
            .child(smooth("note").children(note))
            .child(smooth("trouble").children(trouble))
            .child(smooth("rest").children(is_open.then(|| div().children(head).child(foot))))
            .children(buttons);
        if is_dialog {
            return all.into_any_element();
        }
        // It takes on the color of the note, so nobody mistakes the one for the other.
        let tint = Tint::of(&self.paper(cx), &style);
        let paper = div().absolute().inset_0().rounded(style.metrics.card_radius).bg(tint.soft);
        let paper = paper.border_1().border_color(tint.solid.opacity(0.16)).shown("paper", is_note);
        Card::new().child(paper).child(all).into_any_element()
    }
}
