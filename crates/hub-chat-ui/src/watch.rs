//! The assistant's browser on the hub, live, so that people see each page and each press while it happens.

use std::{sync::Arc, time::Duration};

use futures::StreamExt;
use gpui_kit::base::motion::transition;
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, ObjectFit, RenderImage, SharedString, Task, Window, div, img, px};
use hub_app::{Account, online};
use hub_client::protocol::ai::browser::{BrowserNews, Glimpse};
use hub_ui::{ActiveStyle, AssistantIcon, Icon, StyledText, dialog_content, high, open_beside};
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::{
    motion::{quick, smooth},
    preview::for_screen,
};

/// The browser needs a moment until it is open.
const AGAIN: Duration = Duration::from_millis(400);
/// How long people see where the assistant has pressed.
const POINTS: Duration = Duration::from_millis(1400);
/// How wide it is in a chat, and in a window of its own.
const SMALL: f32 = 520.;
const LARGE: f32 = 1080.;

pub struct Watch {
    image: Option<Arc<RenderImage>>,
    size: (f32, f32),
    address: SharedString,
    title: SharedString,
    /// Where the assistant has pressed last, and how often it has pressed so far.
    pointer: Option<(f32, f32)>,
    presses: usize,
    is_private: bool,
    _follows: Task<()>,
}

impl Watch {
    /// Looks on until nobody keeps this any more.
    pub fn new(conversation: Uuid, cx: &mut Context<Self>) -> Self {
        let ai = Account::session(cx).ai();
        // Only as many as can be shown. The hub leaves out the older ones when this is slower.
        let (tell, mut heard) = mpsc::channel::<Glimpse>(2);
        let follows = online(cx, async move {
            loop {
                if let Ok(glimpses) = ai.browser(conversation).await {
                    let mut glimpses = std::pin::pin!(glimpses);
                    while let Some(glimpse) = glimpses.next().await {
                        if tell.send(glimpse).await.is_err() {
                            return;
                        }
                    }
                }
                tokio::select! {
                    () = tell.closed() => return,
                    () = tokio::time::sleep(AGAIN) => {}
                }
            }
        });
        let follows = cx.spawn(async move |this, cx| {
            let _follows = follows;
            while let Some(glimpse) = heard.recv().await {
                let told = match glimpse {
                    Glimpse::Picture(picture) => {
                        let image = cx.background_executor().spawn(async move { for_screen(&picture) }).await;
                        this.update(cx, |this, cx| this.show(image, cx))
                    }
                    Glimpse::News(news) => this.update(cx, |this, cx| this.hear(news, cx)),
                };
                if told.is_err() {
                    return;
                }
            }
        });
        cx.on_release(|this, cx| {
            if let Some(image) = this.image.take() {
                cx.drop_image(image, None);
            }
        })
        .detach();
        Self {
            image: None,
            size: (1280., 900.),
            address: SharedString::default(),
            title: SharedString::default(),
            pointer: None,
            presses: 0,
            is_private: false,
            _follows: follows,
        }
    }

    fn show(&mut self, image: Option<Arc<RenderImage>>, cx: &mut Context<Self>) {
        let Some(image) = image else { return };
        if let Some(old) = self.image.replace(image) {
            cx.drop_image(old, None);
        }
        self.is_private = false;
        cx.notify();
    }

    fn hear(&mut self, news: BrowserNews, cx: &mut Context<Self>) {
        match news {
            BrowserNews::Size { width, height } => self.size = (width.max(1) as f32, height.max(1) as f32),
            BrowserNews::Page { address, title } => (self.address, self.title) = (address.into(), title.into()),
            BrowserNews::Pointer { x, y } => {
                self.presses += 1;
                self.pointer = Some((x, y));
                let press = self.presses;
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(POINTS).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.presses == press {
                            this.pointer = None;
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
            BrowserNews::Private => {
                self.is_private = true;
                if let Some(old) = self.image.take() {
                    cx.drop_image(old, None);
                }
            }
            // The last picture stays until another one comes.
            BrowserNews::Gone | BrowserNews::Unknown => {}
        }
        cx.notify();
    }

    /// Whether there is something to see yet.
    pub fn is_there(&self) -> bool {
        self.image.is_some() || self.is_private
    }

    /// The page with its address above it, this wide.
    fn draw(&self, width: f32, window: &mut Window, cx: &mut App) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = &style.colors;
        let height = width * self.size.1 / self.size.0;
        let pointer = self.pointer.map(|(x, y)| {
            let scale = width / self.size.0;
            let x = transition("watch-x", x * scale, smooth(), window, cx);
            let y = transition("watch-y", y * scale, smooth(), window, cx);
            let strength = transition("watch-pointer", 1.0_f32, quick(), window, cx);
            div()
                .absolute()
                .left(px(x - 11.))
                .top(px(y - 11.))
                .opacity(strength)
                .child(AssistantIcon::new("watch-points", px(22.)).working(true))
        });
        let radius = px(12.);
        let words = if self.title.is_empty() { self.address.clone() } else { self.title.clone() };
        let head = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(high(32.))
            .px(px(12.))
            .bg(c.subtle_hover)
            .border_b_1()
            .border_color(c.divider)
            .text_caption(&style)
            .child(Icon::Globe.size(px(12.)).text_color(c.text_secondary))
            .child(div().flex_none().max_w(px(width * 0.5)).truncate().text_color(c.text).child(words))
            .child(div().min_w_0().truncate().text_color(c.text_tertiary).child(self.address.clone()));
        let private = self.is_private.then(|| {
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .child(Icon::Lock.size(px(20.)).text_color(c.text_secondary))
                .child(div().text_caption(&style).text_color(c.text_secondary).child("Hidden while someone signs in"))
        });
        div()
            .w(px(width))
            .max_w_full()
            .rounded(radius)
            .border_1()
            .border_color(c.card_border)
            .bg(c.card)
            .overflow_hidden()
            .child(head)
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(height))
                    .overflow_hidden()
                    .rounded_b(radius)
                    .children(
                        self.image
                            .clone()
                            .map(|image| img(image).size_full().object_fit(ObjectFit::Cover).rounded_b(radius)),
                    )
                    .children(private)
                    .children(pointer),
            )
    }
}

/// How it stands in a chat. A press shows it in a window of its own, live as well.
pub fn in_chat(watch: &Entity<Watch>, window: &mut Window, cx: &mut App) -> impl IntoElement + use<> {
    let page = watch.update(cx, |watch, cx| watch.draw(SMALL, window, cx).into_any_element());
    let title = SharedString::from("Assistant's browser");
    let watch = watch.clone();
    div()
        .id("watch")
        .cursor_pointer()
        .role(gpui_kit::Role::Button)
        .aria_label(title.clone())
        .on_click(move |_, window, cx| {
            let watch = watch.clone();
            let make = move |_: &mut Window, cx: &mut App| {
                cx.new(|cx: &mut Context<Larger>| {
                    cx.observe(&watch, |_, _, cx| cx.notify()).detach();
                    Larger(watch)
                })
            };
            open_beside(title.clone(), px(LARGE + 48.), make, window, cx);
        })
        .child(page)
}

struct Larger(Entity<Watch>);

impl Render for Larger {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = self.0.update(cx, |watch, cx| watch.draw(LARGE, window, cx).into_any_element());
        dialog_content(page, window, cx)
    }
}
