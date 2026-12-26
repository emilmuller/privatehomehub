//! What the hub did on its own to keep photos in order. People see all of it here and can take it back.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, ClickEvent, Context, Div, Entity, EventEmitter, FontWeight, Role, SharedString, Window, div, px,
};
use hub_app::{ASSISTANT_MAY, Account, Loaded, failure, go_to_part, online, words};
use hub_client::{
    Error, Session,
    protocol::{
        Audience, Deed, DeedKind, KeepsOrder, PhotosWaiting,
        ai::{AiChoice, AiUse, AiUseNow, AiUses},
    },
};
use hub_ui::{ActiveStyle, Button, Card, Icon, Kind, Notice, StyledText, Tone, on_off, row, smooth, switch};
use uuid::Uuid;

use crate::{cover::photo, photos::out_of_the_trash, pictures::Pictures};

const SMALL: f32 = 92.;
/// Wider would be hard to read.
const WIDEST: f32 = 860.;

pub struct Order {
    deeds: Loaded<Vec<Deed>>,
    keeps: Loaded<Vec<KeepsOrder>>,
    /// Who looks at the photos.
    uses: Loaded<AiUses>,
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
        Loaded::follow(cx, &["order"], |this: &mut Self| &mut this.uses, uses);
        Self {
            deeds: Loaded::Loading,
            keeps: Loaded::Loading,
            uses: Loaded::Loading,
            pictures: Pictures::of(cx),
            trouble: None,
        }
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

    /// Whether it does, and which AI looks at the photos.
    fn state(&self, cx: &mut Context<Self>) -> Option<Card> {
        let (keeps, uses) = (self.keeps.ready()?, self.uses.ready()?);
        let kinds = [
            (false, "Shared photos", Icon::People, &uses.home, ("ai-models", "Models by task")),
            (true, "Private photos", Icon::Lock, &uses.own, (ASSISTANT_MAY, "Models by task")),
        ];
        let accent = cx.style().colors.accent_text;
        let mut rows = Vec::new();
        for (private, title, icon, uses, (section, part)) in kinds {
            let on = is_on(keeps, private);
            let text = match looks(uses) {
                _ if !on => "Off".into(),
                None => "Analyzed on your hub, without an AI model".into(),
                Some(model) if model.at_home => format!("Analyzed on your hub and by {} at home", model.name),
                Some(model) => format!("Analyzed on your hub, and some are sent to {}", with_provider(model)),
            };
            // Only administrators choose for everyone.
            let may_choose = private || cx.global::<Account>().me.role.is_in_charge();
            let model = may_choose.then(|| {
                Button::new(("model", usize::from(private)), "Change model")
                    .kind(Kind::Subtle)
                    .on_click(move |_, _, cx| go_to_part(section, part, cx))
                    .into_any_element()
            });
            let turn = cx.listener(move |this, on: &bool, _, cx| this.choose(private, *on, cx));
            let id = if private { "organize-private" } else { "organize-shared" };
            let turn = on_off(id, title, on, cx, move |on, window, cx| turn(&on, window, cx)).into_any_element();
            let icon = icon.size(px(20.)).text_color(accent);
            rows.push(row(icon, title, text, model.into_iter().chain([turn]).collect(), !private, cx));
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
                    .child(photo(it, false, px(5.), 1., &self.pictures, window, cx))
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
        let is_sent = self.uses.ready().is_some_and(|uses| {
            [&uses.home, &uses.own].into_iter().filter_map(|uses| looks(uses)).any(|model| !model.at_home)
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
                 you've organized yourself.",
            ))
            .when(is_sent, |this| {
                this.child(
                    quiet(
                        "AI looks at some of the photos to name albums, choose covers, pick the best of similar photos \
                         and recognize screenshots and documents. It gets small copies with the date, the place, the \
                         names of people you've tagged and the events in your calendar. Faces are only recognized on \
                         your hub.",
                    )
                    .pt(px(8.)),
                )
            })
            .children(self.state(cx).map(|state| div().pt(px(16.)).child(state)))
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

async fn uses(session: Session) -> Result<AiUses, Error> {
    session.ai().uses().await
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

/// Which model looks at photos.
fn looks(uses: &[AiUseNow]) -> Option<&AiChoice> {
    uses.iter().find(|now| now.what == AiUse::Photos)?.model.as_ref()
}

/// Who runs it, unless its name says so.
fn with_provider(model: &AiChoice) -> String {
    match model.name.contains(&model.provider) {
        true => model.name.clone(),
        false => format!("{} from {}", model.name, model.provider),
    }
}

/// What the page about the assistant says about photos.
pub struct OrderRow {
    keeps: Loaded<Vec<KeepsOrder>>,
    trouble: Option<SharedString>,
}

impl OrderRow {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Loaded::follow(cx, &["order"], |this: &mut Self| &mut this.keeps, keeps);
        Self { keeps: Loaded::Loading, trouble: None }
    }

    fn choose(&mut self, private: bool, on: bool, cx: &mut Context<Self>) {
        let changed = turned(&mut self.keeps, private, on);
        let answer = online(cx, set_all(Account::session(cx), changed));
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.trouble = answer.err().map(|error| failure(&error, cx));
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }
}

impl Render for OrderRow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut switches = Vec::new();
        for (id, words, private) in [("order-home", "Shared", false), ("order-private", "Private", true)] {
            let Some(keeps) = self.keeps.ready() else { break };
            let on = is_on(keeps, private);
            let turn = cx.listener(move |this, on: &bool, _, cx| this.choose(private, *on, cx));
            switches.push(switch(id, words, on, cx, move |on, window, cx| turn(&on, window, cx)).into_any_element());
        }
        let icon = Icon::Photos.size(px(20.)).text_color(cx.style().colors.accent_text);
        let words =
            self.trouble.clone().unwrap_or_else(|| "Creates albums, and groups similar photos and duplicates.".into());
        row(icon, "Auto-organize photos", words, switches, false, cx)
    }
}
