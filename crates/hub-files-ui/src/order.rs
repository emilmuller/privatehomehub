//! What the hub did on its own to keep photos in order. People see all of it here and can take it back.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, ClickEvent, Context, Div, Entity, EventEmitter, FontWeight, Role, SharedString, Window, div, px,
};
use hub_app::{ASSISTANT_MAY, Account, Loaded, failure, go_to, online, words};
use hub_client::{
    Error, Session,
    protocol::{Audience, Deed, DeedKind, KeepsOrder},
};
use hub_ui::{ActiveStyle, Button, Icon, Kind, Notice, StyledText, Tone, row, smooth, switch};
use uuid::Uuid;

use crate::{
    cover::{follow, photo},
    photos::out_of_the_trash,
    pictures::Pictures,
};

const SMALL: f32 = 92.;
/// Wider would be hard to read.
const WIDEST: f32 = 860.;

pub struct Order {
    deeds: Loaded<Vec<Deed>>,
    keeps: Loaded<Vec<KeepsOrder>>,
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
        Self { deeds: Loaded::Loading, keeps: Loaded::Loading, pictures: follow(cx), trouble: None }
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

    /// Whether it does, which people decide with everything else that happens without being asked.
    fn state(&self, cx: &mut Context<Self>) -> Option<Div> {
        let keeps = self.keeps.ready()?;
        let words = match (is_on(keeps, false), is_on(keeps, true)) {
            (false, false) => "Off",
            (true, false) => "On for shared photos",
            (false, true) => "On for your private photos",
            (true, true) => "On for shared and private photos",
        };
        let change = Button::new("change", "Change").on_click(|_, _, cx| go_to(ASSISTANT_MAY, cx));
        Some(div().flex().items_center().gap(px(14.)).child(div().text_strong(&cx.style()).child(words)).child(change))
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
        div()
            .max_w(px(WIDEST))
            .px(px(16.))
            .pt(px(14.))
            .pb(px(48.))
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(
                "Your hub creates albums for trips and events, groups similar photos and duplicates, and moves \
                 screenshots and photos of documents out of the main view. It never deletes anything or changes what \
                 you've organized yourself. Photos are analyzed on your hub. To name an album, it sends dates, places \
                 and people's names to your AI, but never photos.",
            ))
            .children(self.state(cx).map(|state| state.pt(px(16.)).pb(px(6.))))
            .child(smooth("trouble").children(
                self.trouble.clone().map(|words| Notice::new(Tone::Critical, "Something went wrong").text(words)),
            ))
            .children(deeds)
            .when(nothing, |this| {
                this.child(
                    div()
                        .pt(px(28.))
                        .text_body(&style)
                        .text_color(style.colors.text_tertiary)
                        .child("Nothing organized yet."),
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

/// Whether it keeps order among the private photos, or among any that others see as well.
fn is_on(keeps: &[KeepsOrder], private: bool) -> bool {
    keeps.iter().any(|keeps| keeps.on && (keeps.space == Audience::Private) == private)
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

    /// For the private photos, or for all that others see as well, whether that is everyone at home or a group.
    fn choose(&mut self, private: bool, on: bool, cx: &mut Context<Self>) {
        let Loaded::Ready(all) = &mut self.keeps else { return };
        let mut changed = Vec::new();
        // Seen at once. The hub says the same a moment later.
        for keeps in all.iter_mut().filter(|it| (it.space == Audience::Private) == private) {
            keeps.on = on;
            changed.push(*keeps);
        }
        let session = Account::session(cx);
        let answer = online(cx, async move {
            for keeps in changed {
                session.set_keeps_order(keeps).await?;
            }
            Ok(())
        });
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
