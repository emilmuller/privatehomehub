use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Context, Entity, EventEmitter, Role as Aria, SharedString, Window, div, px, white,
};
use hub_app::{Account, HomePeople, Loaded, failure, keep_in, online, words::until};
use hub_client::{
    Error, Session,
    protocol::{
        Role,
        homes::{HomeState, Homes, OtherHome},
    },
};
use hub_ui::{
    ActiveStyle, Button, Card, Icon, Notice, Painting, Picked, Sky, StyledText, Tone, Toolbar, home_place, menu, paper,
    row, screen, smooth,
};
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::{
    TOPICS, accept, invite,
    look::index_of,
    one,
    village::{self, HALF, HEIGHT, House, Light, Moon, SPOTS, ground},
};

/// As wide as the page gets. The village needs more room than lines to read.
const WIDTH: f32 = 960.;

/// What the page needs from the window that it is in.
pub enum Wish {
    /// To be seen.
    ComeForward,
    /// To write to somebody in another home.
    Write(Uuid),
}

pub struct HomesPage {
    pub homes: Loaded<Homes>,
    /// The one that is shown alone, instead of all of them.
    showing: Option<Uuid>,
    pub trouble: Option<SharedString>,
    village: Entity<Painting>,
    /// What the village shows.
    painted: Option<(Vec<House>, Moon)>,
}

impl EventEmitter<Wish> for HomesPage {}

impl HomesPage {
    /// The one in this window.
    pub fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, |_, cx| Self::new(cx))
    }

    fn new(cx: &mut Context<Self>) -> Self {
        Loaded::follow(cx, TOPICS, |this: &mut Self| &mut this.homes, |session| async move { session.homes().await });
        let village = cx.new(Painting::new);
        // The names stand where the picture has the homes.
        cx.observe(&village, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<HomePeople>(|_, cx| cx.notify()).detach();
        // How long ago something was has to grow by itself.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(60)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self { homes: Loaded::Loading, showing: None, trouble: None, village, painted: None }
    }

    /// Asks the hub for something. What comes of it arrives with everything else that changes.
    pub fn run<F>(&mut self, cx: &mut Context<Self>, call: impl FnOnce(Session) -> F)
    where
        F: Future<Output = Result<(), Error>> + Send + 'static,
    {
        self.trouble = None;
        let call = online(cx, call(Account::session(cx)));
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                if let Err(error) = answer {
                    this.trouble = Some(failure(&error, cx));
                    cx.notify();
                }
            })
        })
        .detach();
        cx.notify();
    }

    /// The homes that are connected.
    pub fn all(&self) -> &[OtherHome] {
        self.homes.ready().map(|homes| homes.homes.as_slice()).unwrap_or_default()
    }

    /// The one that is shown alone. It can go away while somebody looks at it, and then all of them are shown.
    pub fn showing(&self) -> Option<Uuid> {
        self.showing.filter(|showing| self.all().iter().any(|home| home.id == *showing))
    }

    /// Shows one of them, or all.
    pub fn come_forward(&mut self, home: Option<Uuid>, cx: &mut Context<Self>) {
        self.showing = home;
        self.trouble = None;
        cx.emit(Wish::ComeForward);
        cx.notify();
    }

    fn paint(&mut self, cx: &mut Context<Self>) {
        let Some(homes) = self.homes.ready() else { return };
        let mut houses: Vec<_> = homes.homes.iter().map(house).collect();
        if houses.is_empty() {
            houses = vec![House { seed: 0, light: Light::Dreamt }; 2];
        }
        let sky = Sky::at(&ZonedDateTime::now(), home_place(cx));
        // Nobody sees less than a hundredth of a month.
        let moon = Moon { phase: (sky.moon_phase as f32 * 100.).round() / 100., is_turned: sky.leftward };
        if self.painted.as_ref().is_none_or(|(before, above)| (before, above) != (&houses, &moon)) {
            self.painted = Some((houses.clone(), moon));
            self.village.update(cx, |village, cx| {
                village.show(move |width, height| village::paint(&houses, moon, width, height), cx);
            });
        }
    }

    /// The picture, with the names of the homes under them.
    fn village(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let width = self.village.read(cx).size().width.as_f32();
        let homes = self.homes.ready().map(|homes| homes.homes.as_slice()).unwrap_or_default();
        let room = village::room(width);
        let mut names: Vec<AnyElement> = Vec::new();
        if width > 0. {
            let ours: SharedString = Account::session(cx).hub().info().name.clone().into();
            let state = if homes.is_empty() { "Your home" } else { "You" };
            names.push(name(0., width, ours, state, cx).into_any_element());
        }
        for (home, (x, _)) in homes.iter().zip(SPOTS).take(room) {
            let state = match home.state {
                HomeState::Here => "Online",
                HomeState::Away { .. } => "Offline",
                HomeState::Ended { .. } => "Disconnected",
            };
            let id = home.id;
            let look = cx.listener(move |this, _, _, cx| this.come_forward(Some(id), cx));
            names.push(
                name(x, width, home.name.clone().into(), state, cx)
                    .id(("house", index_of(id)))
                    .role(Aria::Button)
                    .aria_label(format!("{}, {state}", home.name))
                    .on_click(look)
                    .into_any_element(),
            );
        }
        let more = homes.len().saturating_sub(room);
        let more = (more > 0 && width > 0.).then(|| {
            let words = if more == 1 { "and 1 more home".to_owned() } else { format!("and {more} more homes") };
            div()
                .absolute()
                .right(px(18.))
                .bottom(px(12.))
                .text_caption(&style)
                .text_color(white().opacity(0.7))
                .child(words)
        });
        div()
            .relative()
            .w_full()
            .h(px(HEIGHT))
            .rounded(cx.style().metrics.card_radius)
            .overflow_hidden()
            // What it begins with, until it is painted.
            .bg(gpui_kit::linear_gradient(
                180.,
                gpui_kit::linear_color_stop(gpui_kit::rgb(0x0c1336), 0.),
                gpui_kit::linear_color_stop(gpui_kit::rgb(0x2a3370), 0.8),
            ))
            .child(self.village.clone())
            .children(names)
            .children(more)
    }

    /// What somebody sees who has not connected any home yet.
    fn beginning(&self, is_owner: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let words = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .pt(px(10.))
            .child(div().text_title(&style).text_center().child("Connect with friends' homes"))
            .child(
                div().max_w(px(560.)).text_body(&style).text_center().text_color(style.colors.text_secondary).child(
                    "Message, call and share albums with friends who have their own hub. They only see what \
                            you share with them.",
                ),
            );
        let ways = if is_owner {
            let invite =
                way(Icon::Send, "Invite a home", "Create an invitation for one home. It's valid for a week.", cx)
                    .child(
                        Button::new("invite", "Invite a home")
                            .primary()
                            .large()
                            .wide()
                            .on_click(cx.listener(|this, _, window, cx| this.invite(window, cx))),
                    );
            let accept =
                way(Icon::Named("mail-open"), "Got an invitation?", "Paste the message your friends sent you.", cx)
                    .child(
                        Button::new("accept", "Use an invitation")
                            .large()
                            .wide()
                            .on_click(cx.listener(|this, _, window, cx| this.accept(window, cx))),
                    );
            div().flex().flex_wrap().gap(px(16.)).child(invite).child(accept).into_any_element()
        } else {
            Notice::new(Tone::Info, "Only the hub's owner can connect homes")
                .text("You decide whether people in other homes can find you.")
                .into_any_element()
        };
        div().flex().flex_col().gap(px(22.)).child(words).child(ways).into_any_element()
    }

    fn toolbar(&self, is_owner: bool, cx: &mut Context<Self>) -> Toolbar {
        let toolbar = Toolbar::new("Other homes");
        // Until there is one, both ways to begin are on the page.
        if self.all().is_empty() || !is_owner {
            return toolbar;
        }
        let options = vec![
            Picked::from("Invite a home").icon(Icon::Send).note("Create an invitation to send them"),
            Picked::from("Use an invitation").icon(Icon::Named("mail-open")).note("Paste the message they sent you"),
        ];
        let button = Button::new("connect", "Connect a home").icon(Icon::Add).folds().opens_menu();
        let this = cx.weak_entity();
        toolbar.right(menu("connect-menu", button, Anchor::TopRight, options, move |index, window, cx| {
            let _ =
                this.update(cx, |this, cx| if index == 0 { this.invite(window, cx) } else { this.accept(window, cx) });
        }))
    }

    fn invite(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(homes) = self.homes.ready().cloned() {
            window.defer(cx, move |window, cx| invite::Invite::open(homes, window, cx));
        }
    }

    fn accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(homes) = self.homes.ready().cloned() {
            window.defer(cx, move |window, cx| accept::Accept::open(homes, window, cx));
        }
    }

    /// Invitations that nobody has used yet.
    fn waiting(&self, homes: &Homes, cx: &mut Context<Self>) -> Option<AnyElement> {
        let style = cx.style();
        if homes.invitations.is_empty() {
            return None;
        }
        let mut card = Card::new().flush();
        for (index, open) in homes.invitations.iter().enumerate() {
            let id = open.id;
            let take_back =
                Button::new(("take-back", index), "Cancel invitation").on_click(cx.listener(move |this, _, _, cx| {
                    this.run(cx, |session| async move { session.take_back_home_invitation(id).await });
                }));
            card = card.child(row(
                Icon::Send.size(px(20.)).text_color(style.colors.text_secondary),
                "Invitation pending",
                format!("For one home, expires {}", until(open.expires_at)),
                vec![take_back.into_any_element()],
                index == 0,
                cx,
            ));
        }
        Some(card.into_any_element())
    }

    fn body(&self, homes: &Homes, is_owner: bool, cx: &mut Context<Self>) -> AnyElement {
        let waiting = self.waiting(homes, cx);
        let content = if homes.homes.is_empty() {
            self.beginning(is_owner, cx)
        } else {
            let cards = homes.homes.iter().map(|home| one::card(home, is_owner, cx).into_any_element());
            div().flex().flex_col().gap(px(12.)).children(cards.collect::<Vec<_>>()).into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .child(smooth("waiting").children(waiting.map(|it| div().pb(px(16.)).child(it))))
            .child(content)
            .into_any_element()
    }
}

fn house(home: &OtherHome) -> House {
    let light = match home.state {
        HomeState::Here => Light::On,
        HomeState::Away { .. } => Light::Off,
        HomeState::Ended { .. } => Light::Ended,
    };
    House { seed: (index_of(home.id) >> 8) as u32, light }
}

/// The name of a home, right below it.
fn name(x: f32, width: f32, name: SharedString, state: &'static str, cx: &App) -> gpui_kit::Div {
    let style = cx.style();
    div()
        .absolute()
        .left(px(village::middle(width) + x - HALF))
        .top(px(ground(x) - 70.))
        .w(px(HALF * 2.))
        .pt(px(84.))
        .flex()
        .flex_col()
        .items_center()
        .child(div().max_w_full().px(px(4.)).truncate().text_strong(&style).text_color(white()).child(name))
        .child(div().text_caption(&style).text_color(white().opacity(0.66)).child(state))
}

/// One way to begin.
fn way(icon: Icon, title: &'static str, text: &'static str, cx: &App) -> gpui_kit::Div {
    let style = cx.style();
    let radius = style.metrics.card_radius;
    div()
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_w(px(280.))
        .gap(px(16.))
        .p(px(20.))
        .rounded(radius)
        .child(paper(radius))
        .child(
            div()
                .flex()
                .flex_1()
                .gap(px(14.))
                .child(icon.size(px(22.)).mt(px(2.)).text_color(style.colors.accent_text))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(3.))
                        .child(div().text_subtitle(&style).child(title))
                        .child(div().text_body(&style).text_color(style.colors.text_secondary).child(text)),
                ),
        )
}

impl Render for HomesPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_owner = cx.global::<Account>().me.role == Role::Owner;
        let showing = self.showing();
        let one = showing.and_then(|id| self.homes.ready()?.homes.iter().find(|home| home.id == id)).cloned();
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, words));
        let trouble = smooth("trouble").in_gap(px(18.)).children(trouble);
        let page = div().flex().flex_col().gap(px(18.)).max_w(px(WIDTH)).mx_auto();
        let (toolbar, content) = match (one, &self.homes) {
            (Some(home), Loaded::Ready(homes)) => {
                let content = page.child(trouble).child(one::page(&home, homes, is_owner, cx));
                (one::toolbar(&home, is_owner, cx), content)
            }
            _ => {
                self.paint(cx);
                let body = match &self.homes {
                    Loaded::Ready(homes) => self.body(homes, is_owner, cx),
                    other => other.show(cx, |_| div().into_any_element()),
                };
                (self.toolbar(is_owner, cx), page.child(self.village(cx)).child(trouble).child(body))
            }
        };
        let id = SharedString::from(showing.map_or_else(|| "homes".to_owned(), |home| format!("home-{home}")));
        let content = div().id(id).size_full().overflow_y_scroll().px(px(28.)).pt(px(20.)).pb(px(36.)).child(content);
        screen(toolbar.inner(), content, cx)
    }
}
