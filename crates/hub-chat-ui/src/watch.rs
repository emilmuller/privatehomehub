//! The assistant's browser on the hub, live, so that people see each page and each press while it happens.

use std::{cell::Cell, iter, rc::Rc, sync::Arc, time::Duration};

use futures::StreamExt;
use gpui_kit::base::motion::transition;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Bounds, Context, Div, Entity, EventEmitter, ObjectFit, Pixels, Point, RenderImage, SharedString, Stateful,
    Task, Window, canvas, div, img, px,
};
use hub_app::{Account, online};
use hub_client::protocol::ai::browser::{BrowserNews, Glimpse, PasskeyAsk, SignInState};
use hub_ui::{
    ActiveStyle, AssistantIcon, Icon, Reachable, StyledText, dialog_content, high,
    motion::{MOVES, Moves as _},
    open_beside,
};
use tokio::sync::mpsc;
use uuid::Uuid;

/// The browser needs a moment until it is open.
const AGAIN: Duration = Duration::from_millis(400);
/// How long people see where the assistant has pressed.
const POINTS: Duration = Duration::from_millis(1400);
/// How wide it is beside a question, in a chat, and in a window of its own.
const BESIDE: f32 = 320.;
const SMALL: f32 = 520.;
const LARGE: f32 = 1080.;

/// The page is closed or no longer in front. If another one is there, that is shown next.
pub struct Gone;

impl EventEmitter<Gone> for Watch {}

/// The website asks for a passkey of whoever uses the page.
pub struct AsksPasskey(pub PasskeyAsk);

impl EventEmitter<AsksPasskey> for Watch {}

/// The page itself. It fills the room that it gets.
pub struct Watch {
    /// The conversation, or whatever else the page is open for.
    id: Uuid,
    image: Option<Arc<RenderImage>>,
    size: (f32, f32),
    address: SharedString,
    title: SharedString,
    sign_in: SignInState,
    /// Where the assistant has pressed last, and how often it has pressed so far.
    pointer: Option<(f32, f32)>,
    presses: usize,
    /// Where it is in the window, since it was drawn the last time.
    place: Rc<Cell<Bounds<Pixels>>>,
    /// How many pixels of the screen it is wide.
    wide: Rc<Cell<Pixels>>,
    _follows: Task<()>,
}

/// All news of what has arrived since the last time, and the picture that is still true. Pictures can come faster than this
/// computer draws them, and then nobody should see what was there a while ago, or hear later that the page is closed.
fn newest(arrived: impl Iterator<Item = Glimpse>) -> (Vec<BrowserNews>, Option<Vec<u8>>) {
    let (mut news, mut picture) = (Vec::new(), None);
    for glimpse in arrived {
        match glimpse {
            Glimpse::Picture(newer) => picture = Some(newer),
            Glimpse::News(one) => news.push(one),
        }
    }
    (news, picture)
}

impl Watch {
    /// Looks on until nobody keeps this any more.
    pub fn new(id: Uuid, cx: &mut Context<Self>) -> Self {
        let ai = Account::session(cx).ai();
        let (tell, mut heard) = mpsc::unbounded_channel::<Glimpse>();
        let follows = online(cx, async move {
            loop {
                if let Ok(glimpses) = ai.browser(id).await {
                    let mut glimpses = std::pin::pin!(glimpses);
                    while let Some(glimpse) = glimpses.next().await {
                        if tell.send(glimpse).is_err() {
                            return;
                        }
                    }
                }
                tokio::select! {
                    () = tell.closed() => return,
                    () = hub_tasks::sleep(AGAIN) => {}
                }
            }
        });
        let wide: Rc<Cell<Pixels>> = Rc::default();
        let shown = wide.clone();
        let follows = cx.spawn(async move |this, cx| {
            let _follows = follows;
            while let Some(first) = heard.recv().await {
                let (news, picture) = newest(iter::once(first).chain(iter::from_fn(|| heard.try_recv().ok())));
                if this.update(cx, |this, cx| news.into_iter().for_each(|news| this.hear(news, cx))).is_err() {
                    return;
                }
                let Some(picture) = picture else { continue };
                let wide = Some(shown.get());
                let image = cx.background_executor().spawn(async move { for_screen(&picture, wide) }).await;
                if this.update(cx, |this, cx| this.show(image, cx)).is_err() {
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
            id,
            image: None,
            size: (1280., 900.),
            address: SharedString::default(),
            title: SharedString::default(),
            sign_in: SignInState::default(),
            pointer: None,
            presses: 0,
            place: Rc::default(),
            wide,
            _follows: follows,
        }
    }

    fn show(&mut self, image: Option<Arc<RenderImage>>, cx: &mut Context<Self>) {
        let Some(image) = image else { return };
        if let Some(old) = self.image.replace(image) {
            cx.drop_image(old, None);
        }
        cx.notify();
    }

    fn hear(&mut self, news: BrowserNews, cx: &mut Context<Self>) {
        match news {
            BrowserNews::Size { width, height } => self.size = (width.max(1) as f32, height.max(1) as f32),
            BrowserNews::Page { address, title } => (self.address, self.title) = (address.into(), title.into()),
            BrowserNews::SignIn { is } => self.sign_in = is,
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
            // The last picture stays until another one comes.
            BrowserNews::Gone => cx.emit(Gone),
            BrowserNews::Passkey { ask } => cx.emit(AsksPasskey(ask)),
            BrowserNews::Unknown => {}
        }
        cx.notify();
    }

    /// Whether there is something to see yet.
    pub fn is_there(&self) -> bool {
        self.image.is_some()
    }

    /// How far somebody is with signing in there.
    pub fn sign_in(&self) -> SignInState {
        self.sign_in
    }

    pub fn address(&self) -> SharedString {
        self.address.clone()
    }

    pub fn title(&self) -> SharedString {
        if self.title.is_empty() { self.address.clone() } else { self.title.clone() }
    }

    /// How high it is for each pixel that it is wide.
    pub fn ratio(&self) -> f32 {
        self.size.1 / self.size.0
    }

    /// Where a place in the window is on the page, in its own measures.
    pub fn spot(&self, position: Point<Pixels>) -> (f32, f32) {
        let (scale, corner) = self.fit();
        let on_page = |position: Pixels, from: Pixels, corner: Pixels, size: f32| {
            (f32::from(position - from - corner) / scale.max(f32::EPSILON)).clamp(0., size)
        };
        let from = self.place.get().origin;
        (on_page(position.x, from.x, corner.x, self.size.0), on_page(position.y, from.y, corner.y, self.size.1))
    }

    /// How large the page is shown, and where its corner is in the room that it has.
    fn fit(&self) -> (f32, Point<Pixels>) {
        let room = self.place.get().size;
        let scale = (f32::from(room.width) / self.size.0).min(f32::from(room.height) / self.size.1).max(0.);
        let left = |room: Pixels, size: f32| (room - px(size * scale)) / 2.;
        (scale, Point { x: left(room.width, self.size.0), y: left(room.height, self.size.1) })
    }
}

impl Render for Watch {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (place, wide) = (self.place.clone(), self.wide.clone());
        let measure = move |bounds: Bounds<Pixels>, window: &mut Window, _: &mut App| {
            place.set(bounds);
            wide.set(bounds.size.width * window.scale_factor());
        };
        let measure = canvas(measure, |_, (), _, _| {}).absolute().inset_0();
        let pointer = self.pointer.map(|(x, y)| {
            let (scale, corner) = self.fit();
            let x = transition("watch-x", f32::from(corner.x) + x * scale, MOVES.transition(), window, cx);
            let y = transition("watch-y", f32::from(corner.y) + y * scale, MOVES.transition(), window, cx);
            let light = AssistantIcon::new("watch-points", px(22.)).working(true);
            div().absolute().left(px(x - 11.)).top(px(y - 11.)).child(light)
        });
        let page = self.image.clone().map(|image| img(image).size_full().object_fit(ObjectFit::Contain));
        div().relative().size_full().overflow_hidden().child(measure).children(page).children(pointer)
    }
}

/// Not much wider than it is shown, because the screen leaves out
/// rows of pixels when it makes something a lot smaller, and nobody can read what is left.
pub fn for_screen(picture: &[u8], wide: Option<Pixels>) -> Option<Arc<RenderImage>> {
    let mut pixels = image::load_from_memory(picture).ok()?.into_rgba8();
    let wide = wide.map(f32::from).filter(|wide| *wide >= 1. && *wide * 1.3 < pixels.width() as f32);
    if let Some(wide) = wide {
        let high = wide * pixels.height() as f32 / pixels.width() as f32;
        pixels = image::imageops::thumbnail(&pixels, wide.round() as u32, high.round().max(1.) as u32);
    }
    Some(hub_ui::for_screen(pixels))
}

/// How it stands in a chat. A press shows it in a window of its own, live as well.
pub fn in_chat(watch: &Entity<Watch>, cx: &mut App) -> impl IntoElement + use<> {
    card(watch, SMALL, cx)
}

/// The page beside a question about it.
pub fn beside_question(watch: &Entity<Watch>, cx: &mut App) -> impl IntoElement + use<> {
    card(watch, BESIDE, cx).flex_none()
}

fn card(watch: &Entity<Watch>, wide: f32, cx: &mut App) -> Stateful<Div> {
    let style = cx.style();
    let c = &style.colors;
    let shown = watch.read(cx);
    let (id, title, address, ratio) = (shown.id, shown.title(), shown.address(), shown.ratio());
    let name = SharedString::from("Assistant's browser");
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
        .child(div().flex_none().max_w(px(wide / 2.)).truncate().text_color(c.text).child(title))
        .child(div().min_w_0().truncate().text_color(c.text_tertiary).child(address));
    div()
        .id("watch")
        .w(px(wide))
        .max_w_full()
        .rounded(px(12.))
        .border_1()
        .border_color(c.edge)
        .bg(c.card)
        .overflow_hidden()
        .cursor_pointer()
        .hover(|this| this.border_color(c.text_tertiary))
        .role(gpui_kit::Role::Button)
        .aria_label(name.clone())
        .reachable(cx)
        .on_click(move |_, window, cx| {
            let make = move |_: &mut Window, cx: &mut App| {
                let watch = cx.new(|cx| Watch::new(id, cx));
                cx.new(|cx: &mut Context<Larger>| {
                    cx.observe(&watch, |_, _, cx| cx.notify()).detach();
                    Larger(watch)
                })
            };
            open_beside(name.clone(), px(LARGE + 48.), make, window, cx);
        })
        .child(head)
        .child(div().w_full().h(px(wide * ratio)).child(watch.clone()))
}

struct Larger(Entity<Watch>);

impl Render for Larger {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let height = LARGE * self.0.read(cx).ratio();
        dialog_content(div().w(px(LARGE)).h(px(height)).child(self.0.clone()), window, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slow_computer_draws_only_the_newest_picture() {
        let page = |title: &str| BrowserNews::Page { address: "https://example.com/".into(), title: title.into() };
        let arrived = [
            Glimpse::Picture(vec![1]),
            Glimpse::News(page("Sign in")),
            Glimpse::Picture(vec![2]),
            Glimpse::Picture(vec![3]),
            Glimpse::News(page("Welcome")),
            Glimpse::News(BrowserNews::Gone),
        ];
        let (news, picture) = newest(arrived.into_iter());
        assert_eq!((news, picture), (vec![page("Sign in"), page("Welcome"), BrowserNews::Gone], Some(vec![3])));
        assert_eq!(newest([Glimpse::News(BrowserNews::Gone)].into_iter()), (vec![BrowserNews::Gone], None));
    }
}
