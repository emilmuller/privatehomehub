//! The TVs and speakers that are in the network already, for whoever adds a device. They need no code.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, EventEmitter, SharedString, div, px};
use hub_app::{Account, AskHub, Loaded, failure};
use hub_client::protocol::house::{AddNearby, NEARBY, Nearby as Found};
use hub_ui::{ActiveStyle, Button, FormGroup, Notice, StyledText, Tone, form_item};
use hub_views::house::maker_and_model;
use uuid::Uuid;

use crate::signs;

pub struct Nearby {
    all: Loaded<Vec<Found>>,
    /// The one that somebody has just chosen.
    asked: Option<String>,
    trouble: Option<SharedString>,
}

/// This one is in the smart home now, as the device with this id there.
pub struct Added(pub Uuid);

impl EventEmitter<Added> for Nearby {}

impl Nearby {
    pub fn new(cx: &mut Context<Self>) -> Self {
        // What the hub knows is there at once. Whoever was off until now says so a moment later.
        Loaded::follow(cx, &[NEARBY], |this: &mut Self| &mut this.all, |session| async move { session.nearby(false).await });
        let session = Account::session(cx);
        cx.ask(async move { session.nearby(true).await }, |_, _, _| {}).detach();
        Self { all: Loaded::Loading, asked: None, trouble: None }
    }

    fn add(&mut self, id: String, cx: &mut Context<Self>) {
        if self.asked.is_some() {
            return;
        }
        (self.asked, self.trouble) = (Some(id.clone()), None);
        cx.notify();
        let session = Account::session(cx);
        cx.ask(async move { session.add_nearby(&AddNearby { id }).await }, |this, answer, cx| {
            this.asked = None;
            match answer {
                Ok(added) => cx.emit(Added(added.inside)),
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
    }

    fn one(&self, found: &Found, cx: &mut Context<Self>) -> AnyElement {
        let (id, is_asked) = (found.id.clone(), self.asked.as_ref() == Some(&found.id));
        let picture = signs::named(if found.is_tv { "tv" } else { "speaker" }).size(px(28.)).painted();
        let add = Button::new(SharedString::from(format!("add {id}")), "Add")
            .busy(is_asked)
            .disabled(self.asked.is_some() && !is_asked)
            .on_click(cx.listener(move |this, _, _, cx| this.add(id.clone(), cx)));
        form_item(picture, found.name.clone(), maker_and_model(&found.maker, &found.model), cx).child(add).into_any_element()
    }
}

/// Nothing if there are none, or if the hub is too old to look for them.
pub fn list(nearby: &Entity<Nearby>, cx: &mut App) -> Option<AnyElement> {
    nearby.update(cx, |this, cx| {
        let all = this.all.ready().filter(|all| !all.is_empty())?.clone();
        let rows: Vec<_> = all.iter().map(|found| this.one(found, cx)).collect();
        let style = cx.style();
        let trouble = this.trouble.clone().map(|words| Notice::new(Tone::Critical, "Couldn't add the device").text(words));
        let group = FormGroup::new().title("In your network").children(rows);
        let list = div().flex().flex_col().gap(px(8.)).text_body(&style).child(group).children(trouble);
        Some(list.into_any_element())
    })
}
