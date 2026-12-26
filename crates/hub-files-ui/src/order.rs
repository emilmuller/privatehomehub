//! What the hub did on its own to keep photos in order. People see all of it here and can take it back.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, Entity, EventEmitter, FontWeight, Pixels, Role, SharedString, Window,
    div, px,
};
use hub_app::{Account, AiSeesRows, Loaded, did_not_work, failure, online, words};
use hub_client::{
    Error, Session,
    protocol::{Audience, Deed, DeedKind, KeepsOrder, PhotosWaiting, ai::AiSees},
};
use hub_ui::{
    ActiveStyle, Button, Card, Choice, Icon, Kind, Notice, Picked, StyledText, Tone, heading, row, row_within, smooth,
};
use hub_views::autonomy::{LEVELS_OF_PHOTOS, about_photos};
use uuid::Uuid;

use crate::{cover::photo, photos::out_of_the_trash, pictures::Pictures};

const SMALL: f32 = 92.;
/// Wider would be hard to read.
const WIDEST: f32 = 860.;

pub struct Order {
    deeds: Loaded<Vec<Deed>>,
    keeps: Loaded<Vec<KeepsOrder>>,
    /// Whether the AI looks at the photos, and which one.
    sees: Entity<AiSeesRows>,
    pictures: Entity<Pictures>,
    trouble: Option<SharedString>,
}

/// Somebody wants to see what this was about.
pub enum OrderEvent {
    Album(Uuid),
    Screenshots,
    Papers,
}

impl EventEmitter<OrderEvent> for Order {}

impl Order {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Loaded::follow(cx, &["order", "files", "albums"], |this: &mut Self| &mut this.deeds, deeds);
        Loaded::follow(cx, &["order"], |this: &mut Self| &mut this.keeps, keeps);
        let sees = cx.new(|cx| AiSeesRows::new(AiSees::Photos, cx));
        cx.observe(&sees, |_, _, cx| cx.notify()).detach();
        Self { deeds: Loaded::Loading, keeps: Loaded::Loading, sees, pictures: Pictures::of(cx), trouble: None }
    }

    fn call<F>(&mut self, call: impl FnOnce(Session) -> F, cx: &mut Context<Self>)
    where
        F: Future<Output = Result<(), Error>> + Send + 'static,
    {
        let answer = online(cx, call(Account::session(cx)));
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.trouble = answer.err().map(|error| failure(&error, cx));
                cx.notify();
            })
        })
        .detach();
    }

    fn undo(&mut self, id: Uuid, undone: bool, cx: &mut Context<Self>) {
        // Seen at once. The hub says the same a moment later.
        if let Loaded::Ready(deeds) = &mut self.deeds
            && let Some(deed) = deeds.iter_mut().find(|deed| deed.id == id)
        {
            deed.undone = undone;
        }
        self.call(async move |session: Session| session.undo_deed(id, undone).await, cx);
        cx.notify();
    }

    fn clear_copies(&mut self, deed: Uuid, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let answer = online(cx, async move { session.clear_copies(deed).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(ids) => {
                        this.trouble = None;
                        out_of_the_trash(ids, cx);
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
    }

    fn choose(&mut self, private: bool, on: bool, cx: &mut Context<Self>) {
        let changed = turned(&mut self.keeps, private, on);
        self.call(move |session| set_all(session, changed), cx);
        cx.notify();
    }

    /// Somebody wants the AI to see all of them, whatever that costs.
    fn show_waiting(&mut self, private: bool, cx: &mut Context<Self>) {
        let mut spaces = Vec::new();
        if let Loaded::Ready(all) = &mut self.keeps {
            for keeps in all.iter_mut().filter(|it| is_private(it) == private && it.waits.is_some()) {
                keeps.waits = None;
                spaces.push(keeps.space);
            }
        }
        let show = async move |session: Session| {
            for space in spaces {
                session.show_waiting_photos(space).await?;
            }
            Ok(())
        };
        self.call(show, cx);
        cx.notify();
    }

    /// Whether it does.
    fn state(&self, cx: &mut Context<Self>) -> Option<Card> {
        let keeps = self.keeps.ready()?;
        let accent = cx.style().colors.accent_text;
        let mut rows = Vec::new();
        for (private, title, icon) in [(false, "Shared photos", Icon::People), (true, "Private photos", Icon::Lock)] {
            let on = is_on(keeps, private);
            let level = LEVELS_OF_PHOTOS[usize::from(on)];
            let turn = cx.listener(move |this, on: &bool, _, cx| this.choose(private, *on, cx));
            let id = if private { "organize-private" } else { "organize-shared" };
            let menu = level_choice(id, on, px(180.), move |on, window, cx| turn(&on, window, cx));
            rows.push(row(icon.size(px(20.)).text_color(accent), title, about_photos(level), vec![menu], !private, cx));
        }
        Some(Card::new().flush().children(rows))
    }

    /// What the AI has not looked at yet, because of what it costs.
    fn waiting(&self, private: bool, cx: &mut Context<Self>) -> Option<Notice> {
        let keeps = self.keeps.ready()?;
        let waits = keeps.iter().filter(|keeps| keeps.on && is_private(keeps) == private).filter_map(|it| it.waits);
        let PhotosWaiting { photos, dollars } =
            waits.reduce(|a, b| PhotosWaiting { photos: a.photos + b.photos, dollars: a.dollars + b.dollars })?;
        let kind = if private { "private" } else { "shared" };
        let title = match photos {
            1 => format!("1 {kind} photo hasn't been sent to AI"),
            _ => format!("{} {kind} photos haven't been sent to AI", words::count(photos as u64)),
        };
        let show = Button::new(("send", usize::from(private)), "Send")
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.show_waiting(private, cx)));
        let text = format!("Sending them costs about ${dollars:.2}. This month's limit for {kind} photos is reached.");
        Some(Notice::new(Tone::Info, title).text(text).child(div().flex().pt(px(8.)).child(show)))
    }

    fn deed(&self, deed: &Deed, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let (icon, title) = told(deed);
        let id = deed.id;
        let undone = deed.undone;
        let private = if deed.space == Audience::Private { ", private" } else { "" };
        let (words, sign) = if undone { ("Redo", Icon::Repeat) } else { ("Undo", Icon::Undo) };
        let button = Button::new(SharedString::from(format!("undo-{id}")), words)
            .icon(sign)
            .kind(Kind::Subtle)
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.undo(id, !undone, cx)));
        let clear = (deed.what == DeedKind::Copies && !undone && deed.count > 0).then(|| {
            let words = if deed.count == 1 { "Move duplicate to trash" } else { "Move duplicates to trash" };
            Button::new(SharedString::from(format!("clear-{id}")), words)
                .icon(Icon::Delete)
                .kind(Kind::Subtle)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.clear_copies(id, cx)))
        });
        let opens = match deed.what {
            _ if undone => None,
            DeedKind::Album => deed.album.map(OrderEvent::Album),
            DeedKind::Screenshots => Some(OrderEvent::Screenshots),
            DeedKind::Papers => Some(OrderEvent::Papers),
            DeedKind::Alike | DeedKind::Copies => None,
        };
        let shown: Vec<AnyElement> = deed
            .photos
            .iter()
            .map(|it| {
                div()
                    .relative()
                    .flex_none()
                    .size(px(SMALL))
                    .child(photo(it, false, px(5.), &self.pictures, window, cx))
                    .into_any_element()
            })
            .collect();
        let pictures = div()
            .id(SharedString::from(format!("deed-{id}")))
            .flex()
            .gap(px(6.))
            .overflow_hidden()
            .rounded(px(5.))
            .when(undone, |this| this.opacity(0.4))
            .children(shown)
            .when_some(opens, |this, opens| {
                let opens = std::cell::Cell::new(Some(opens));
                this.role(Role::Button).aria_label(title.clone()).on_click(cx.listener(
                    move |_, _: &ClickEvent, _, cx| {
                        if let Some(opens) = opens.take() {
                            cx.emit(opens);
                        }
                    },
                ))
            });
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .py(px(18.))
            .border_b_1()
            .border_color(style.colors.divider)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(icon.size(px(22.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_body(&style)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .when(undone, |this| this.text_color(style.colors.text_tertiary))
                                    .child(title),
                            )
                            .child(div().text_caption(&style).child(format!("{}{private}", words::ago(deed.at)))),
                    )
                    .children(clear)
                    .child(button),
            )
            .child(pictures)
            .into_any_element()
    }

    fn page(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let deeds = self.deeds.ready().cloned().unwrap_or_default();
        let nothing = deeds.is_empty() && self.deeds.ready().is_some();
        let deeds: Vec<AnyElement> = deeds.iter().map(|deed| self.deed(deed, window, cx)).collect();
        let quiet = |words: &'static str| div().text_note(&style).child(words);
        let sees = self.sees.read(cx).about().map(|about| {
            let title = heading("Let AI look at photos", about, cx);
            div().pt(px(24.)).flex().flex_col().gap(px(10.)).child(title).child(self.sees.clone())
        });
        div()
            .max_w(px(WIDEST))
            .px(px(16.))
            .pt(px(14.))
            .pb(px(48.))
            .flex()
            .flex_col()
            .child(quiet(
                "Your hub creates albums for trips and events, groups similar photos and duplicates, and moves \
                 screenshots and photos of documents out of the main view. It never deletes anything or changes what \
                 you've organized yourself. Faces are only recognized on your hub.",
            ))
            .children(self.state(cx).map(|state| div().pt(px(16.)).child(state)))
            .children(sees)
            .child(smooth("trouble").children(
                self.trouble.clone().map(|words| Notice::new(Tone::Critical, "Something went wrong").text(words)),
            ))
            .children([false, true].map(|private| {
                let id = if private { "waits-private" } else { "waits-shared" };
                smooth(id).children(self.waiting(private, cx).map(|notice| div().pt(px(12.)).child(notice)))
            }))
            .children(deeds)
            .when(nothing, |this| {
                this.child(
                    div()
                        .pt(px(28.))
                        .text_body(&style)
                        .text_color(style.colors.text_tertiary)
                        .child("No changes so far. New photos are organized automatically."),
                )
            })
            .child(
                div()
                    .pt(px(28.))
                    .text_caption(&style)
                    .text_color(style.colors.text_tertiary)
                    .child("City names from GeoNames, CC BY 4.0."),
            )
    }
}

impl Render for Order {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.page(window, cx)
    }
}

fn told(deed: &Deed) -> (Icon, SharedString) {
    let count = deed.count;
    let (icon, title) = match deed.what {
        DeedKind::Album => {
            let name = deed.name.as_deref().unwrap_or("Album");
            (Icon::Album, format!("Created album “{name}” with {count} photos"))
        }
        DeedKind::Screenshots if count == 1 => (Icon::Phone, "Moved 1 screenshot to Screenshots".into()),
        DeedKind::Screenshots => (Icon::Phone, format!("Moved {count} screenshots to Screenshots")),
        DeedKind::Papers if count == 1 => (Icon::Notes, "Moved 1 photo to Documents".into()),
        DeedKind::Papers => (Icon::Notes, format!("Moved {count} photos to Documents")),
        DeedKind::Copies if deed.undone => (Icon::Copy, "Found duplicates".into()),
        DeedKind::Copies => {
            let copies =
                if count == 1 { "1 duplicate".to_owned() } else { format!("{} duplicates", words::count(count)) };
            let room = if deed.bytes > 0 { format!(", {}", words::size(deed.bytes as i64)) } else { String::new() };
            (Icon::Copy, format!("Grouped {copies}{room}"))
        }
        DeedKind::Alike => (Icon::Copy, format!("Grouped {count} similar photos")),
    };
    (icon, title.into())
}

async fn deeds(session: Session) -> Result<Vec<Deed>, Error> {
    session.deeds().await
}

async fn keeps(session: Session) -> Result<Vec<KeepsOrder>, Error> {
    session.keeps_order().await
}

fn is_private(keeps: &KeepsOrder) -> bool {
    keeps.space == Audience::Private
}

/// Whether it keeps order among the private photos, or among any that others see as well.
fn is_on(keeps: &[KeepsOrder], private: bool) -> bool {
    keeps.iter().any(|keeps| keeps.on && is_private(keeps) == private)
}

/// Turns it on or off for the private photos, or for all that others see as well, whether that is everyone at home or a
/// group. Seen at once: the hub says the same a moment later.
fn turned(keeps: &mut Loaded<Vec<KeepsOrder>>, private: bool, on: bool) -> Vec<KeepsOrder> {
    let Loaded::Ready(all) = keeps else { return Vec::new() };
    let these = all.iter_mut().filter(|keeps| is_private(keeps) == private);
    these
        .map(|keeps| {
            keeps.on = on;
            *keeps
        })
        .collect()
}

async fn set_all(session: Session, changed: Vec<KeepsOrder>) -> Result<(), Error> {
    for keeps in changed {
        session.set_keeps_order(keeps).await?;
    }
    Ok(())
}

/// The menu for how the AI keeps the private photos in order, or those that others see as well.
fn level_choice(
    id: &'static str,
    on: bool,
    width: Pixels,
    on_pick: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let names = LEVELS_OF_PHOTOS.map(|level| Picked::from(level.name()).note(about_photos(level)));
    let selected = LEVELS_OF_PHOTOS.iter().position(|level| level.acts() == on);
    Choice::new(id, names.into(), selected)
        .width(width)
        .on_pick(move |index, window, cx| on_pick(LEVELS_OF_PHOTOS[index].acts(), window, cx))
        .into_any_element()
}

/// What the page about the assistant's autonomy says about the private photos, or about those that others see as well.
pub struct OrderLine {
    is_private: bool,
    keeps: Loaded<Vec<KeepsOrder>>,
}

impl OrderLine {
    pub fn new(is_private: bool, cx: &mut Context<Self>) -> Self {
        Loaded::follow(cx, &["order"], |this: &mut Self| &mut this.keeps, keeps);
        Self { is_private, keeps: Loaded::Loading }
    }

    fn choose(&mut self, on: bool, cx: &mut Context<Self>) {
        let changed = turned(&mut self.keeps, self.is_private, on);
        let answer = online(cx, set_all(Account::session(cx), changed));
        cx.spawn(async move |this, cx| {
            let Err(error) = answer.await else { return };
            let _ = this.update(cx, |this, cx| {
                did_not_work("Couldn't change the autonomy.", &error, cx);
                turned(&mut this.keeps, this.is_private, !on);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for OrderLine {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let line = self.keeps.ready().map(|keeps| {
            let this = cx.weak_entity();
            let menu = level_choice("photos", is_on(keeps, self.is_private), px(206.), move |on, _, cx| {
                let _ = this.update(cx, |this, cx| this.choose(on, cx));
            });
            row_within("Photos", None, vec![menu], cx)
        });
        div().children(line)
    }
}
