use std::{collections::HashSet, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, Role as Aria, SharedString, Window, div, px, white};
use hub_app::{Account, HomePeople, Loaded, failure, keep_in, online, words::until};
use hub_client::{
    Error, Session,
    protocol::{
        Role,
        homes::{HomeState, Homes, OtherHome},
    },
};
use hub_ui::{
    ActiveStyle, Button, Card, Icon, Kind, Notice, Painting, Sky, StyledText, Tone, Toolbar, home_place, page_width,
    paper, row, screen, smooth,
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
/// Tools need less room than their names.
const ROOM_FOR_WORDS: f32 = 560.;

pub struct HomesPage {
    pub homes: Loaded<Homes>,
    /// Homes that show everything about them. `None` until somebody has opened or closed one.
    open: Option<HashSet<Uuid>>,
    pub trouble: Option<SharedString>,
    village: Entity<Painting>,
    /// What the village shows.
    painted: Option<(Vec<House>, Moon)>,
}

impl HomesPage {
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
        Self { homes: Loaded::Loading, open: None, trouble: None, village, painted: None }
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

    /// With a single home there is nothing to choose from, so it is open from the beginning.
    fn is_open(&self, home: Uuid) -> bool {
        match &self.open {
            Some(open) => open.contains(&home),
            None => self.homes.ready().is_some_and(|homes| homes.homes.len() == 1),
        }
    }

    pub fn turn(&mut self, home: Uuid, cx: &mut Context<Self>) {
        let was_open = self.is_open(home);
        let open = self.open.get_or_insert_default();
        if was_open {
            open.remove(&home);
        } else {
            open.insert(home);
        }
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
                HomeState::Here => "Here now",
                HomeState::Away { .. } => "Away",
                HomeState::Ended { .. } => "Ended",
            };
            let id = home.id;
            let look = cx.listener(move |this, _, _, cx| this.turn(id, cx));
            names.push(
                name(x, width, home.name.clone().into(), state, cx)
                    .id(("house", index_of(id)))
                    .role(Aria::Button)
                    .aria_label(format!("{}, {state}", home.name))
                    .cursor_pointer()
                    .on_click(look)
                    .into_any_element(),
            );
        }
        let more = homes.len().saturating_sub(room);
        let more = (more > 0 && width > 0.).then(|| {
            let words = if more == 1 { "and one more home".to_owned() } else { format!("and {more} more homes") };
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
            .child(div().text_title(&style).text_center().child("Bring your friends' homes next to yours"))
            .child(
                div()
                    .max_w(px(560.))
                    .text_body(&style)
                    .text_center()
                    .text_color(style.colors.text_secondary)
                    .child("Your families can find each other then. They see only what somebody here shares with them, and you can end it at any time."),
            );
        let ways = if is_owner {
            let invite = way(
                Icon::Send,
                "Invite a home",
                "You get a message to send to your friends. It works for one home, for a week.",
                cx,
            )
            .child(Button::new("invite", "Invite a home").primary().large().wide().on_click(cx.listener(Self::invite)));
            let accept = way(
                Icon::Named("mail-open"),
                "You got an invitation",
                "Copy the message that your friends sent you, and paste it here.",
                cx,
            )
            .child(Button::new("accept", "Use an invitation").large().wide().on_click(cx.listener(Self::accept)));
            div().flex().flex_wrap().gap(px(16.)).child(invite).child(accept).into_any_element()
        } else {
            Notice::new(Tone::Info, "Whoever runs your hub connects it with other homes")
                .text("You decide yourself whether people there can find you, as soon as there is one.")
                .into_any_element()
        };
        div().flex().flex_col().gap(px(22.)).child(words).child(ways).into_any_element()
    }

    fn invite(&mut self, _: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(homes) = self.homes.ready().cloned() {
            window.defer(cx, move |window, cx| invite::Invite::open(homes, window, cx));
        }
    }

    fn accept(&mut self, _: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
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
                Button::new(("take-back", index), "Take back").on_click(cx.listener(move |this, _, _, cx| {
                    this.run(cx, |session| async move { session.take_back_home_invitation(id).await });
                }));
            card = card.child(row(
                Icon::Send.size(px(20.)).text_color(style.colors.text_secondary),
                "An invitation is on its way",
                format!("Works for one home, until {}", until(open.expires_at)),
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
            let cards = homes
                .homes
                .iter()
                .map(|home| one::card(home, homes, is_owner, self.is_open(home.id), cx).into_any_element());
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.paint(cx);
        let is_owner = cx.global::<Account>().me.role == Role::Owner;
        let has_homes = self.homes.ready().is_some_and(|homes| !homes.homes.is_empty());
        let mut toolbar = Toolbar::new("Homes");
        if has_homes && is_owner {
            let accept = if page_width(window, cx) < px(ROOM_FOR_WORDS) {
                Button::icon_only("accept", Icon::Named("mail-open"), "Use an invitation")
            } else {
                Button::new("accept", "Use an invitation").kind(Kind::Subtle)
            };
            toolbar = toolbar.right(accept.on_click(cx.listener(Self::accept))).right(
                Button::new("invite", "Invite a home").icon(Icon::Add).primary().on_click(cx.listener(Self::invite)),
            );
        }
        let body = match &self.homes {
            Loaded::Ready(homes) => self.body(homes, is_owner, cx),
            other => other.show(cx, |_| div().into_any_element()),
        };
        let content = div().id("homes").size_full().overflow_y_scroll().px(px(28.)).pt(px(20.)).pb(px(36.)).child(
            div()
                .flex()
                .flex_col()
                .gap(px(18.))
                .max_w(px(WIDTH))
                .mx_auto()
                .child(self.village(cx))
                .child(
                    smooth("trouble")
                        .in_gap(px(18.))
                        .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words))),
                )
                .child(body),
        );
        screen(toolbar, content, cx)
    }
}
