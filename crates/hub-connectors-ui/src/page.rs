//! The page in the settings: every connector and how it is, and a place to add one.

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, HomePeople, Loaded, failure, online, seen_by_icon};
use hub_client::protocol::{
    Audience,
    connectors::{CONNECTORS, ChangeConnector, Connector, ConnectorState},
};
use hub_ui::{
    ActiveStyle, Button, Card, Icon, Notice, Reachable, Tone, heading, in_order, letter_tile, menu, on_off, page, row,
    smooth,
};
use uuid::Uuid;

use crate::{
    add::add,
    details::{act, change_here, offers},
    finder::{Chosen, Finder},
    look::state,
    open_details, sign_in_again,
};

pub struct Page {
    connectors: Loaded<Vec<Connector>>,
    finder: Entity<Finder>,
    trouble: Option<SharedString>,
}

impl Page {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Loaded::follow(
            cx,
            &[CONNECTORS],
            |this: &mut Self| &mut this.connectors,
            |session| async move { session.connectors().await },
        );
        let finder = cx.new(|cx| Finder::new(window, cx));
        cx.subscribe_in(&finder, window, |_, finder, Chosen(offer): &Chosen, window, cx| {
            let offer = (**offer).clone();
            finder.update(cx, |finder, cx| finder.clear(window, cx));
            // The dialog reads the window, so it opens when this update is over.
            window.defer(cx, move |window, cx| add(offer, window, cx));
        })
        .detach();
        Self { connectors: Loaded::Loading, finder, trouble: None }
    }

    /// Turns it on or off for the assistant of whoever is here. Everybody else keeps it as it is.
    fn turn(&mut self, id: Uuid, is_off: bool, cx: &mut Context<Self>) {
        self.trouble = None;
        let change = ChangeConnector { is_off: Some(is_off), ..Default::default() };
        let known = self.connectors.ready_mut().and_then(|all| all.iter_mut().find(|one| one.id == id));
        let Some(known) = known else { return };
        change_here(known, &change);
        let session = Account::session(cx);
        let answer = online(cx, async move { session.change_connector(id, &change).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                if let Err(error) = answer {
                    this.trouble = Some(failure(&error, cx));
                    if let Some(known) =
                        this.connectors.ready_mut().and_then(|all| all.iter_mut().find(|one| one.id == id))
                    {
                        known.is_off = !is_off;
                    }
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn row(&self, connector: &Connector, first: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let (id, name) = (connector.id, connector.name.clone());
        let key = |what: &str| SharedString::from(format!("{what}-{id}"));
        let whose = (!connector.is_mine).then(|| HomePeople::name(connector.added_by, cx)).flatten();
        let text = match whose {
            Some(who) => format!("{}. Added by {who}.", state(connector).trim_end_matches('.')),
            None => state(connector),
        };
        let shared = (connector.audience != Audience::Private).then(|| {
            let icon = seen_by_icon(connector.audience).size(px(16.));
            icon.text_color(style.colors.text_tertiary).into_any_element()
        });
        let sign_in = matches!(connector.state, ConnectorState::SignIn { .. }).then(|| {
            let name = name.clone();
            Button::new(key("sign-in"), "Sign in")
                .on_click(move |_, window, cx| sign_in_again(id, name.clone(), window, cx))
                .into_any_element()
        });
        let turn = cx.listener(move |this, on: &bool, _, cx| this.turn(id, !*on, cx));
        let is_on = on_off(key("on"), format!("Use {name}"), !connector.is_off, cx, move |on, window, cx| {
            turn(&on, window, cx)
        });
        let known = connector.clone();
        let more = Button::icon_only(key("more"), Icon::More, format!("More options for {name}"));
        let more = menu(key("menu"), more, Anchor::TopRight, offers(connector), move |index, window, cx| {
            act(&known, index, window, cx);
        });
        let mut actions: Vec<_> = shared.into_iter().chain(sign_in).collect();
        actions.extend([is_on.into_any_element(), more.into_any_element()]);
        // What is in the row has clicks of its own.
        let actions = div()
            .id(key("actions"))
            .flex()
            .items_center()
            .gap(px(8.))
            .children(actions)
            .on_click(|_, _, cx: &mut App| cx.stop_propagation());
        div()
            .id(key("connector"))
            .hover(|this| this.bg(style.colors.subtle_hover))
            .reachable(cx)
            .on_click(move |_, window, cx| open_details(id, name.clone(), window, cx))
            .child(row(
                letter_tile(&connector.name, px(36.), cx),
                connector.name.clone(),
                text,
                vec![actions.into_any_element()],
                first,
                cx,
            ))
            .into_any_element()
    }

    fn list(&self, connectors: &[Connector], cx: &mut Context<Self>) -> Option<AnyElement> {
        if connectors.is_empty() {
            return None;
        }
        let rows = connectors.iter().enumerate().map(|(index, one)| (one.id, self.row(one, index == 0, cx)));
        let rows: Vec<_> = rows.collect();
        let words = "Turn a connector off to keep it without your assistant using it.";
        let list = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(heading("Your connectors", words, cx))
            .child(Card::new().flush().child(in_order("connectors", px(0.), rows)));
        Some(list.into_any_element())
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let list = match &self.connectors {
            Loaded::Ready(all) => self.list(&all.clone(), cx),
            waiting => Some(waiting.show(cx, |_| div().into_any_element())),
        };
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, words));
        let body = div()
            .flex()
            .flex_col()
            .gap(px(26.))
            .child(smooth("trouble").in_gap(px(26.)).children(trouble))
            .child(smooth("list").in_gap(px(26.)).children(list))
            .child(self.finder.clone());
        let words = "Connectors let your assistant use other services, such as GitHub or Notion. Any service with an MCP \
                     server works.";
        page("connectors", "Connectors", words, body, cx)
    }
}
