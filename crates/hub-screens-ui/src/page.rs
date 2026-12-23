//! One screen: its name, what can be done with it, and what its program shows.

use std::rc::Rc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, Context, Entity, Window, div, px};
use hub_app::{Account, failure, online};
use hub_client::protocol::screens::Screen;
use hub_elements_ui::{Live, Program, Room, icon, make_sure};
use hub_ui::{
    ActiveStyle, Asked, Button, Icon, Picked, Tone, Toolbar, close_dialog, dialog_buttons, menu, open_dialog, screen,
};

use crate::Screens;

pub struct ScreenPage {
    pub screen: Screen,
    live: Entity<Live>,
}

fn name_for_the_ai(screen: &Screen) -> String {
    format!("The screen “{}”", screen.name)
}

impl ScreenPage {
    pub fn new(screen: Screen, cx: &mut Context<Self>) -> Self {
        let screens = Screens::all(cx);
        cx.observe(&screens, |this, screens, cx| {
            let screens = screens.read(cx);
            if let Some(screen) = screens.list().iter().find(|screen| screen.id == this.screen.id)
                && *screen != this.screen
            {
                this.screen = screen.clone();
                let name = name_for_the_ai(&this.screen);
                this.live.update(cx, |live, cx| live.rename(name, cx));
                cx.notify();
            }
        })
        .detach();
        let id = screen.id;
        let program = Program {
            name: name_for_the_ai(&screen).into(),
            room: Room::Page,
            is_live: true,
            touch: Rc::new(move |session, touch| Box::pin(async move { session.screen(id, &touch).await })),
            ask: Rc::new(hub_chat_ui::ask),
        };
        Self { screen, live: cx.new(|cx| Live::new(program, cx)) }
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> Toolbar {
        let style = cx.style();
        let options = vec![
            Picked::from("Change it with the AI").icon(Icon::Sparkle).note("Say what should be different"),
            Picked::from("Remove this screen").icon(Icon::Delete).note("What it shows stays").divided(),
        ];
        let page = cx.weak_entity();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = page.update(cx, |page, cx| match index {
                0 => ask_for_change(page.screen.name.clone(), window, cx),
                _ => ask_to_remove(&page.screen, window, cx),
            });
        };
        let more = Button::icon_only("more", Icon::More, "What can be done with this screen");
        let sign = icon(&self.screen.icon).size(px(16.)).text_color(style.colors.accent_text);
        let mut toolbar = Toolbar::new(self.screen.name.clone()).lead(div().pr(px(3.)).child(sign));
        if self.screen.private {
            toolbar = toolbar.detail("Only you");
        }
        toolbar.right(menu("screen-menu", more, Anchor::TopRight, options, pick))
    }
}

impl Render for ScreenPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        screen(self.toolbar(cx), self.live.clone(), cx)
    }
}

fn ask_to_remove(screen: &Screen, window: &mut Window, cx: &mut Context<ScreenPage>) {
    let id = screen.id;
    let who = if screen.private { "your app" } else { "everybody's app" };
    let question = format!("It goes away from {who}. What it shows stays, and the AI can bring the screen back.");
    let page = cx.weak_entity();
    let then = move |_: &mut Window, cx: &mut App| {
        let session = Account::session(cx);
        let answer = online(cx, async move { session.remove_screen(id).await });
        let page = page.clone();
        cx.spawn(async move |cx| {
            if let Err(error) = answer.await {
                let _ = page.update(cx, |page, cx| {
                    let words = failure(&error, cx);
                    page.live.update(cx, |live, cx| live.say(words, Tone::Critical, cx));
                });
            }
        })
        .detach();
    };
    make_sure(format!("Remove {}?", screen.name), question, "Remove", then, window, cx);
}

/// Where people say what should be different. The AI does it in a conversation.
struct Wish {
    name: String,
    text: Entity<InputState>,
}

impl Wish {
    fn send(&self, window: &mut Window, cx: &mut Context<Self>) {
        let wish = self.text.read(cx).value().trim().to_owned();
        if wish.is_empty() {
            return;
        }
        close_dialog(window, cx);
        hub_chat_ui::ask(format!("Change the screen “{}”: {wish}", self.name), cx);
    }
}

impl Render for Wish {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let send = cx.listener(|this, _, window, cx| this.send(window, cx));
        div().flex().flex_col().gap(px(16.)).child(hub_ui::Field::new(&self.text, "What should be different?")).child(
            dialog_buttons(
                Button::new("ask", "Ask the AI").icon(Icon::Sparkle).primary().on_click(send),
                Button::new("no", "Cancel").on_click(|_, window, cx| close_dialog(window, cx)),
                None,
                cx,
            ),
        )
    }
}

fn ask_for_change(name: String, window: &mut Window, cx: &mut Context<ScreenPage>) {
    use gpui_kit::Focusable;

    let title = format!("Change {name}");
    let make = |window: &mut Window, cx: &mut Context<Wish>| {
        let hint = "Such as: sort it by shop, or add a column for who buys it";
        let text = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        cx.subscribe_in(&text, window, |this: &mut Wish, _, event, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.send(window, cx);
            }
        })
        .detach();
        Wish { name, text }
    };
    let make = |window: &mut Window, cx: &mut App| {
        let view = cx.new(|cx| make(window, cx));
        let focus = view.read(cx).text.focus_handle(cx);
        Asked::focused(view, focus)
    };
    open_dialog(title, px(460.), make, window, cx);
}
