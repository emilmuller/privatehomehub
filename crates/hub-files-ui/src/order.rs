//! What the hub did on its own to keep photos in order. People see all of it here and can take it back.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, ClickEvent, Context, Div, Entity, EventEmitter, FontWeight, Role, SharedString, Window, div, px,
};
use hub_app::{Account, Loaded, failure, online, words};
use hub_client::{
    Error, Session,
    protocol::{Deed, DeedKind, KeepsOrder, Space},
};
use hub_ui::{ActiveStyle, Button, Icon, Kind, Notice, StyledText, Tone, smooth, switch};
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

    fn switches(&self, cx: &mut Context<Self>) -> Div {
        let keeps = self.keeps.ready().into_iter().flatten().map(|keeps| {
            let space = keeps.space;
            let (id, words) = match space {
                Space::Household => ("order-household", "The photos of everybody at home"),
                Space::Private => ("order-private", "Your private photos"),
            };
            let this = cx.entity().downgrade();
            switch(id, words, keeps.on, cx, move |on, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    if let Loaded::Ready(all) = &mut this.keeps {
                        all.iter_mut().filter(|it| it.space == space).for_each(|it| it.on = on);
                    }
                    let keeps = KeepsOrder { space, on };
                    this.call(async move |session: Session| session.set_keeps_order(keeps).await, cx);
                    cx.notify();
                });
            })
            .into_any_element()
        });
        div().flex().flex_wrap().gap_x(px(28.)).gap_y(px(10.)).children(keeps.collect::<Vec<_>>())
    }

    fn deed(&self, deed: &Deed, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let (icon, title) = told(deed);
        let id = deed.id;
        let undone = deed.undone;
        let private = if deed.space == Space::Private { ", only you see this" } else { "" };
        let (words, sign) = if undone { ("Do it after all", Icon::Repeat) } else { ("Undo", Icon::Undo) };
        let button = Button::new(SharedString::from(format!("undo-{id}")), words)
            .icon(sign)
            .kind(Kind::Subtle)
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.undo(id, !undone, cx)));
        let clear = (deed.what == DeedKind::Copies && !undone && deed.count > 0).then(|| {
            let words = if deed.count == 1 { "Move the copy to the trash" } else { "Move the copies to the trash" };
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
                this.role(Role::Button).aria_label(title.clone()).cursor_pointer().on_click(cx.listener(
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
                "Your hub makes albums of trips and parties, puts the best of many equal photos in front and copies \
                 behind the original, and sets screenshots and papers apart. It looks at them at home, never deletes anything, and leaves alone what you \
                 did yourself. To find a good name for an album it asks the AI of your home, which gets the days, places \
                 and names, but no photo.",
            ))
            .child(self.switches(cx).pt(px(16.)).pb(px(6.)))
            .child(smooth("trouble").children(
                self.trouble.clone().map(|words| Notice::new(Tone::Critical, "That did not work").text(words)),
            ))
            .children(deeds)
            .when(nothing, |this| {
                this.child(
                    div()
                        .pt(px(28.))
                        .text_body(&style)
                        .text_color(style.colors.text_tertiary)
                        .child("There was nothing to put in order yet."),
                )
            })
            .child(
                div()
                    .pt(px(28.))
                    .text_caption(&style)
                    .text_color(style.colors.text_tertiary)
                    .child("The names of towns are from GeoNames, CC BY 4.0."),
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
            (Icon::Album, format!("Made the album “{name}” with {count} photos"))
        }
        DeedKind::Screenshots if count == 1 => (Icon::Phone, "Set a screenshot apart".into()),
        DeedKind::Screenshots => (Icon::Phone, format!("Set {count} screenshots apart")),
        DeedKind::Papers if count == 1 => (Icon::Notes, "Set a photo of a paper apart".into()),
        DeedKind::Papers => (Icon::Notes, format!("Set {count} photos of papers apart")),
        DeedKind::Copies if deed.undone => (Icon::Copy, "Found copies of photos".into()),
        DeedKind::Copies => {
            let copies = if count == 1 { "a copy".to_owned() } else { format!("{} copies", words::count(count)) };
            let room = if deed.bytes > 0 { format!(", {}", words::size(deed.bytes as i64)) } else { String::new() };
            (Icon::Copy, format!("Put {copies} behind the original{room}"))
        }
        DeedKind::Alike => (Icon::Copy, format!("Put the best of {count} photos that are alike in front")),
    };
    (icon, title.into())
}

async fn deeds(session: Session) -> Result<Vec<Deed>, Error> {
    session.deeds().await
}

async fn keeps(session: Session) -> Result<Vec<KeepsOrder>, Error> {
    session.keeps_order().await
}
