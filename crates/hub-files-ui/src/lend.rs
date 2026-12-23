//! Letting other homes see an album.

use std::collections::HashMap;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, SharedString, Window, div, px};
use hub_app::{Account, Loaded, failure, go_to, online};
use hub_client::protocol::homes::{HOMES, HomeState, Homes, OtherHome};
use hub_ui::{
    ActiveStyle, Button, Icon, Kind, Notice, StyledText, Tone, close_dialog, dialog_buttons, open_dialog, smooth,
    switch,
};
use uuid::Uuid;

struct Lend {
    album: Uuid,
    homes: Loaded<Homes>,
    /// What somebody has just switched, until the hub says the same.
    switched: HashMap<Uuid, bool>,
    trouble: Option<SharedString>,
}

/// Asks which homes may see an album.
pub fn ask(album: Uuid, name: SharedString, window: &mut Window, cx: &mut App) {
    let make = move |_: &mut Window, cx: &mut App| {
        cx.new(|cx: &mut Context<Lend>| {
            Loaded::follow(cx, &[HOMES], |this: &mut Lend| &mut this.homes, async |session| session.homes().await);
            Lend { album, homes: Loaded::Loading, switched: HashMap::new(), trouble: None }
        })
    };
    open_dialog(format!("Share “{name}”"), px(420.), make, window, cx);
}

impl Lend {
    fn may_see(&self, home: &OtherHome) -> bool {
        let album = self.album.to_string();
        let sees = home.shares.iter().any(|share| share.area == "photos" && share.item == album);
        self.switched.get(&home.id).copied().unwrap_or(sees)
    }

    fn set(&mut self, home: Uuid, on: bool, cx: &mut Context<Self>) {
        self.switched.insert(home, on);
        self.trouble = None;
        let (session, album) = (Account::session(cx), self.album);
        let answer = online(cx, async move { session.share_album(album, home, on).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                if let Err(error) = answer {
                    this.switched.remove(&home);
                    this.trouble = Some(failure(&error, cx));
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }
}

impl Render for Lend {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let quiet = |words: &'static str| div().text_body(&style).text_color(style.colors.text_secondary).child(words);
        let homes: Vec<OtherHome> = self.homes.ready().map(|all| all.homes.clone()).unwrap_or_default();
        let homes: Vec<_> = homes.into_iter().filter(|home| !matches!(home.state, HomeState::Ended { .. })).collect();
        let nobody = homes.is_empty() && self.homes.ready().is_some();
        let this = cx.weak_entity();
        let switches = homes.into_iter().map(|home| {
            let (this, id) = (this.clone(), home.id);
            let on_change = move |on, _: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.set(id, on, cx));
            };
            switch(id, home.name.clone(), self.may_see(&home), cx, on_change)
        });
        let words = match nobody {
            true => "Your home is not connected with another one yet. Once it is, you can share albums with it.",
            false => {
                "They see everything in the album, also what you add later. They do not see where a photo was taken."
            }
        };
        let done = if nobody {
            Button::new("connect", "Connect a home").icon(Icon::Named("homes")).kind(Kind::Primary).on_click(
                |_, window, cx| {
                    close_dialog(window, cx);
                    go_to("homes", cx);
                },
            )
        } else {
            Button::new("done", "Done").kind(Kind::Primary).on_click(|_, window, cx| close_dialog(window, cx))
        };
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(quiet(words))
            .child(smooth("homes").children(switches.map(|switch| div().py(px(6.)).child(switch))))
            .child(
                smooth("trouble")
                    .in_gap(px(18.))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Caution, words))),
            )
            .child(done_row(done, nobody, cx))
    }
}

fn done_row(done: Button, can_leave: bool, cx: &App) -> impl IntoElement {
    if can_leave {
        let not_now = Button::new("cancel", "Not now").on_click(|_, window, cx| close_dialog(window, cx));
        return dialog_buttons(done, not_now, None, cx).into_any_element();
    }
    div().flex().justify_end().child(done).into_any_element()
}
