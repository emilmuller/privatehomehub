//! Where somebody writes a post: words, photos, and who sees it.

use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, ClipboardEntry, ClipboardItem, Context, Entity, EventEmitter, ExternalPaths, FocusHandle,
    Focusable, Pixels, Role, SharedString, Subscription, Window, black, div, px, white,
};
use hub_app::{Account, DraggedFiles, ask_files, failure, half_written, keep_half_written, online};
use hub_client::{
    Source,
    protocol::{ChangePost, LONGEST_POST, MOST_IN_A_POST, Post, WallPhoto},
};
use hub_files_ui::{Shelf, Shot, choose_photos};
use hub_ui::{
    ActiveStyle, Asked, Avatar, Button, EmojiPicker, Icon, Picked, PickedEmoji, StyledText, close_dialog,
    dialog_buttons, flyout, go_on_with, menu, open_dialog, page_width, smooth, well, wide,
};
use uuid::Uuid;

use crate::{
    audience::{Friends, in_words},
    outbox::{Draft, Load, bring_all, ids},
};

const FACE: Pixels = px(42.);
const TILE: Pixels = px(84.);
/// Where a new post waits that somebody has begun to write.
const NEW: &str = "post";
/// Below this, who sees a post gets a line of its own.
pub const NARROW: f32 = 560.;

pub struct Composer {
    text: Entity<TextareaState>,
    shots: Vec<Shot>,
    /// Other homes that will see it. Everybody at home always does.
    homes: Vec<Uuid>,
    friends: Entity<Friends>,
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
}

/// Somebody wrote a post, and nothing of it is left here.
pub struct Wrote(pub Draft);

impl EventEmitter<Wrote> for Composer {}

impl Composer {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = &cx.global::<Account>().me.person.name;
        let first = name.split_whitespace().next().unwrap_or(name);
        let asks = format!("What's new, {first}?");
        let text = cx.new(|cx| {
            let mut text = TextareaState::new(window, cx).auto_grow(2, 16).placeholder(asks);
            go_on_with(half_written(NEW, cx).unwrap_or_default(), &mut text, window, cx);
            text
        });
        let typing = cx.subscribe_in(&text, window, |this, _, event, window, cx| match event {
            // Enter begins a new line here, because people write more than one.
            InputEvent::PressEnter { secondary: true, .. } => this.done(window, cx),
            InputEvent::Change => {
                this.trouble = None;
                this.keep(cx);
                cx.notify();
            }
            _ => cx.notify(),
        });
        let friends = Friends::of(cx);
        cx.observe(&friends, |_, _, cx| cx.notify()).detach();
        Self {
            text,
            shots: Vec::new(),
            homes: Vec::new(),
            friends,
            shelf: Shelf::new(cx),
            emoji: None,
            looking: 0,
            changes: None,
            saving: None,
            trouble: None,
            _typing: typing,
        }
    }

    /// Asks what a post should be from now on, in a dialog.
    pub fn change(post: Post, window: &mut Window, cx: &mut App) {
        let make = move |window: &mut Window, cx: &mut App| {
            let composer = cx.new(|cx| {
                let mut this = Self::new(window, cx);
                let shots = post.photos.iter().cloned().map(Shot::Hub).collect();
                let draft = Draft { id: post.id, text: post.text.clone(), shots, homes: post.homes.clone() };
                this.changes = Some(post);
                this.fill(draft, window, cx);
                this
            });
            let focus = composer.focus_handle(cx);
            Asked::focused(composer, focus)
        };
        open_dialog("Edit post", px(600.), make, window, cx);
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.text.update(cx, |text, cx| text.focus(window, cx));
    }

    pub fn is_empty(&self, cx: &App) -> bool {
        self.shots.is_empty() && self.text.read(cx).value().trim().is_empty()
    }

    /// Lets somebody go on with what they wrote.
    pub fn fill(&mut self, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        self.text.update(cx, |text, cx| {
            text.set_value("", window, cx);
            // Unlike a value that is set, this leaves the cursor at the end.
            text.insert(draft.text, window, cx);
        });
        (self.shots, self.homes) = (draft.shots, draft.homes);
        self.keep(cx);
        self.focus(window, cx);
        cx.notify();
    }

    /// Whoever comes back later finds what they have begun to write.
    fn keep(&self, cx: &mut Context<Self>) {
        if self.changes.is_none() {
            let text = self.text.read(cx).value();
            keep_half_written(NEW, text, cx);
        }
    }

    fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_empty(cx) || self.looking > 0 || self.saving.is_some() {
            return;
        }
        let text = self.text.read(cx).value().trim().to_owned();
        let length = text.chars().count();
        if length > LONGEST_POST {
            self.trouble = Some(format!("This is {} characters over the limit.", length - LONGEST_POST).into());
            return cx.notify();
        }
        if let Some(post) = &self.changes {
            return self.save(post.id, text, window, cx);
        }
        self.text.update(cx, |field, cx| field.set_value("", window, cx));
        self.keep(cx);
        let draft = Draft {
            id: Uuid::now_v7(),
            text,
            shots: std::mem::take(&mut self.shots),
            homes: std::mem::take(&mut self.homes),
        };
        self.trouble = None;
        cx.emit(Wrote(draft));
        cx.notify();
    }

    fn save(&mut self, post: Uuid, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let (load, all) = bring_all(&self.shots, |this: &mut Self| Some(&mut this.shots), cx);
        self.saving = Some(load);
        self.trouble = None;
        cx.spawn_in(window, async move |this, cx| {
            let answer = match all.await {
                Ok(()) => {
                    let asked = this.update(cx, |this, cx| {
                        let change = ChangePost {
                            text: Some(text),
                            photos: Some(ids(&this.shots)),
                            homes: Some(this.homes.clone()),
                        };
                        let session = Account::session(cx);
                        online(cx, async move { session.change_post(post, &change).await })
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
            format!("You can add up to {MOST_IN_A_POST} photos to a post. To share more, create an album.").into()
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
                    this.trouble = Some("You can only add photos and videos to a post.".into());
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
        let answer = online(cx, async move {
            let mut photos = Vec::new();
            for &id in ids.iter() {
                photos.extend(WallPhoto::of(&session.file(id).await?));
            }
            Ok(photos)
        });
        self.looking += 1;
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| {
                this.looking -= 1;
                match answer {
                    Ok(photos) if photos.is_empty() => {
                        this.trouble = Some("You can only add photos and videos to a post.".into());
                    }
                    Ok(photos) => this.take(photos.into_iter().map(Shot::Hub).collect(), cx),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                this.focus(window, cx);
                cx.notify();
            })
        })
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
        let photos = menu(
            "photos",
            Button::new("add-photos", "Photos").icon(Icon::Photos),
            Anchor::TopLeft,
            vec![Picked::from("From Photos").icon(Icon::Photos), Picked::from("From this computer").icon(Icon::Folder)],
            move |index, window, cx| {
                let _ = this.update(cx, |this, cx| match index {
                    0 => this.choose_from_hub(window, cx),
                    _ => this.choose_from_here(window, cx),
                });
            },
        );
        let picker = self.emoji.as_ref().map(|(picker, _)| picker.clone());
        let emoji = flyout(
            "emoji",
            Button::icon_only("emoji-button", Icon::Named("react"), "Emoji"),
            Anchor::TopLeft,
            move |_, _| div().children(picker.clone()),
            cx,
        )
        .open(self.emoji.is_some())
        .on_open_change(cx.listener(|this, is_open: &bool, window, cx| this.offer_emoji(*is_open, window, cx)));
        div().flex().flex_none().items_center().gap(px(4.)).child(photos).child(emoji).into_any_element()
    }

    /// Who will see it. Home always does, and other homes if somebody ticks them.
    fn audience(&self, cx: &mut Context<Self>) -> AnyElement {
        let friends = self.friends.read(cx);
        let homes: Vec<_> = friends.connected().map(|home| (home.id, home.name.clone())).collect();
        let names = friends.names(&self.homes);
        let words = if names.is_empty() { "My home".into() } else { in_words(&names) };
        if homes.is_empty() {
            return div().text_caption(&cx.style()).child("Only people in your home can see posts.").into_any_element();
        }
        let icon = if self.homes.is_empty() { Icon::Home } else { Icon::Named("homes") };
        let button = Button::new("who-sees-it", words).icon(icon).opens_menu();
        let options = homes.iter().map(|(id, name)| {
            let home = Picked::from(name.clone()).icon(Icon::Named("homes")).chosen(self.homes.contains(id));
            home.note("Everyone there can see the text and photos")
        });
        let mine = Picked::from("My home").icon(Icon::Home).chosen(true).note("Everyone at home can always see it");
        let options = [mine].into_iter().chain(options).collect();
        let this = cx.weak_entity();
        let button = menu("audience", button, Anchor::TopLeft, options, move |index, _, cx| {
            let Some((id, _)) = index.checked_sub(1).and_then(|index| homes.get(index)) else { return };
            let _ = this.update(cx, |this, cx| {
                match this.homes.iter().position(|home| home == id) {
                    Some(at) => drop(this.homes.remove(at)),
                    None => this.homes.push(*id),
                }
                cx.notify();
            });
        });
        let words = div().flex_none().text_caption(&cx.style()).child("Visible to");
        div().flex().items_center().gap(px(8.)).child(words).child(button).into_any_element()
    }

    /// What somebody should know before others see it.
    fn note(&self) -> Option<String> {
        let private = self.shots.iter().filter(|shot| shot.is_private()).count();
        let whole = if self.homes.is_empty() { "everyone at home" } else { "everyone who can see the post" };
        match private {
            0 => None,
            1 if self.shots.len() == 1 => Some(format!("This photo is private. Posting it shares it with {whole}.")),
            1 => Some(format!("One of these photos is private. Posting it shares it with {whole}.")),
            count => Some(format!("{count} of these photos are private. Posting them shares them with {whole}.")),
        }
    }
}

impl Focusable for Composer {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.text.focus_handle(cx)
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let is_change = self.changes.is_some();
        let me = cx.global::<Account>().me.person.clone();
        let shots = self.shots.clone();
        let tiles: Vec<AnyElement> = shots.iter().map(|shot| self.tile(shot, window, cx)).collect();
        let is_ready = !self.is_empty(cx) && self.looking == 0;
        let this = cx.weak_entity();
        let text = Textarea::new(&self.text)
            .appearance(false)
            .bordered(false)
            .aria_label("New post")
            .on_paste(move |item, window, cx| this.update(cx, |this, cx| this.paste(item, window, cx)).unwrap_or(false))
            .text_reading(&style);
        let is_focused = self.text.focus_handle(cx).is_focused(window);
        let done = match (&self.saving, is_change) {
            (_, false) => Button::new("post", "Post").icon(Icon::Send).primary(),
            (saving, true) => Button::new("save", "Save").primary().busy(saving.is_some()),
        };
        let done = done.disabled(!is_ready).on_click(cx.listener(|this, _, window, cx| this.done(window, cx)));
        let (done, buttons) = match is_change {
            true => {
                let cancel = Button::new("cancel", "Cancel").on_click(|_, window, cx| close_dialog(window, cx));
                (None, Some(div().pt(px(8.)).child(dialog_buttons(done, cancel, None, cx))))
            }
            false => (Some(div().flex_none().self_end().child(done)), None),
        };
        let audience = div().flex().items_center().child(self.audience(cx));
        let foot = div().flex().gap(px(12.)).pt(px(12.));
        let foot = match page_width(window, cx) < wide(NARROW) {
            true => foot
                .flex_col()
                .child(audience)
                .child(div().flex().justify_between().child(self.tools(cx)).children(done)),
            false => foot.items_center().child(self.tools(cx)).child(audience.flex_1().min_w_0()).children(done),
        };
        let note = self.note().map(|words| {
            let icon = Icon::Lock.size(px(14.)).flex_none().text_color(c.text_secondary);
            div().flex().gap(px(8.)).pt(px(12.)).child(icon).child(div().text_caption(&style).child(words))
        });
        let trouble = self
            .trouble
            .clone()
            .map(|words| div().pt(px(12.)).text_caption(&style).text_color(c.critical).child(words));
        let glow = c.selected;
        div()
            .id("composer")
            .w_full()
            .flex()
            .flex_col()
            .drag_over::<ExternalPaths>(move |this, _, _, _| this.bg(glow))
            .drag_over::<DraggedFiles>(move |this, _, _, _| this.bg(glow))
            .on_drop(cx.listener(|this, files: &DraggedFiles, window, cx| this.add_dragged(files, window, cx)))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.add(paths.paths().iter().cloned().map(Source::File).collect(), window, cx);
            }))
            .child(
                div()
                    .flex()
                    .gap(px(12.))
                    .when(!is_change, |this| {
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
            .child(foot)
            .children(buttons)
    }
}
