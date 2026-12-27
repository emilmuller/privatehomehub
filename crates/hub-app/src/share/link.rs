//! The link that opens something in any browser, for people without an account.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, ClipboardItem, Context, SharedString, Window, div, px};
use hub_client::{
    Error, Session,
    protocol::{
        Audience,
        access::Reach,
        homes::{LinkState, MakeLink, OpenLink},
    },
};
use hub_ui::{ActiveStyle, Button, Choice, Icon, Kind, StyledText, close_dialog};
use hub_views::sharing::{about_link, what_a_link_opens};
use jiff::{SignedDuration, Timestamp};

use super::Share;
use crate::{
    Account, AskHub, HomePeople, Loaded, failure, go_to,
    words::{ago, date},
};

/// How long a button says that it copied something.
const COPIED: Duration = Duration::from_secs(3);

/// How long a link can work, in days, and what people read. 0 is until somebody turns it off.
const LASTS: [(&str, i64); 5] =
    [("Never", 0), ("In 1 day", 1), ("In 1 week", 7), ("In 1 month", 30), ("In 1 year", 365)];

/// What happens with the link right now.
#[derive(Default)]
pub(super) struct Doing {
    is_busy: bool,
    is_copied: bool,
}

impl Share {
    /// The link, or how to create one. Nothing where a browser couldn't show the thing.
    pub(super) fn by_link(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let style = cx.style();
        let sharing = self.sharing.ready()?;
        let words = |words: SharedString| {
            div().flex_1().min_w_0().text_caption(&style).text_color(style.colors.text_secondary).child(words)
        };
        let content = match &sharing.link {
            LinkState::Never => return None,
            LinkState::On(link) => self.link(link, cx),
            LinkState::Off => {
                let create = Button::new("create-link", "Create link")
                    .icon(Icon::Link)
                    .busy(self.link.is_busy)
                    .on_click(cx.listener(|this, _, window, cx| this.create_link(window, cx)));
                let words = words("People without an account can open it in a browser.".into());
                div().flex().items_center().gap(px(12.)).child(words).child(create).into_any_element()
            }
            LinkState::Not { why, can_set_up: false } => words(format!("{why}.").into()).into_any_element(),
            LinkState::Not { why, can_set_up: true } => {
                let set_up = Button::new("set-up-address", "Set up").on_click(|_, window, cx| {
                    close_dialog(window, cx);
                    go_to("your-home", cx);
                });
                let words = words(format!("{why}.").into());
                div().flex().items_center().gap(px(12.)).child(words).child(set_up).into_any_element()
            }
        };
        let title = div().text_strong(&style).child("Link");
        Some(div().flex().flex_col().gap(px(8.)).child(title).child(content).into_any_element())
    }

    fn link(&self, link: &OpenLink, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let by = link.by.and_then(|by| HomePeople::who_did(by, cx));
        let about = about_link(link, by.as_deref(), ago);
        let (icon, label) = if self.link.is_copied { (Icon::Check, "Copied") } else { (Icon::Link, "Copy link") };
        let copy = Button::new("copy-link", label)
            .icon(icon)
            .busy(self.link.is_busy)
            .on_click(cx.listener(|this, _, _, cx| this.copy_link(cx)));
        let sign = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(34.))
            .rounded(px(10.))
            .bg(c.accent.opacity(0.12))
            .text_color(c.accent_text)
            .child(Icon::Link.size(px(17.)));
        let name = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(div().text_body(&style).truncate().child("Anyone with the link can view"))
            .children(about.map(|line| div().text_caption(&style).text_color(c.text_secondary).truncate().child(line)));
        let line = div().flex().items_center().gap(px(12.)).child(sign).child(name).child(copy);

        // One that ends at some time has that among its choices, because it is what is chosen.
        let ends = link.until.map(|end| format!("On {}", date(end)).into());
        let options = ends.iter().cloned().chain(LASTS.map(|(words, _)| SharedString::from(words))).collect::<Vec<_>>();
        let first = usize::from(ends.is_some());
        let this = cx.weak_entity();
        let expires = Choice::new("link-ends", options.into_iter().map(Into::into).collect(), Some(0))
            .width(px(186.))
            .on_pick(move |index, _, cx| {
                let Some((_, days)) = index.checked_sub(first).and_then(|index| LASTS.get(index)) else { return };
                let until = (*days > 0).then(|| Timestamp::now() + SignedDuration::from_hours(24 * days));
                _ = this.update(cx, |this, cx| this.set_link(MakeLink { until }, cx));
            });
        let turn_off = Button::new("turn-off-link", "Turn off link")
            .kind(Kind::Subtle)
            .disabled(self.link.is_busy)
            .on_click(cx.listener(|this, _, _, cx| {
                this.with_link(cx, async |session, area, item| session.turn_off_link(&area, &item).await.map(|()| None))
            }));
        let settings = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .pl(px(46.))
            .child(div().text_body(&style).child("Expires"))
            .child(expires)
            .child(div().flex_1())
            .child(turn_off);
        let words = div().text_caption(&style).text_color(c.text_secondary).child(what_a_link_opens(&self.thing.area));
        div().flex().flex_col().gap(px(8.)).child(line).child(settings).child(words).into_any_element()
    }

    /// The assistant has a look first, because nobody knows who will get the link.
    fn create_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sharing) = self.sharing.ready().filter(|_| !self.link.is_busy) else { return };
        let (audience, homes): (Audience, _) = (sharing.audience, sharing.with.iter().map(|with| with.home).collect());
        let what = self.thing.about_to(Reach { audience, homes, by_link: true });
        self.link.is_busy = true;
        self.look_first(what, window, cx, |this, settled, cx| {
            this.link.is_busy = false;
            if settled.is_some_and(|settled| settled.by_link) {
                this.with_link(cx, async |session, area, item| {
                    session.make_link(&area, &item, &MakeLink { until: None }).await.map(Some)
                });
            }
        });
        cx.notify();
    }

    fn copy_link(&mut self, cx: &mut Context<Self>) {
        self.with_link(cx, async |session, area, item| session.link_address(&area, &item).await.map(Some));
    }

    fn set_link(&mut self, wish: MakeLink, cx: &mut Context<Self>) {
        self.with_link(cx, async move |session, area, item| session.make_link(&area, &item, &wish).await.map(|_| None));
    }

    /// Does something with the link, and then shows how it is. What comes of it is put on the clipboard.
    fn with_link<F>(&mut self, cx: &mut Context<Self>, act: impl FnOnce(Session, String, String) -> F + Send + 'static)
    where
        F: Future<Output = Result<Option<String>, Error>> + Send,
    {
        let Some(item) = self.thing.only().map(str::to_owned).filter(|_| !self.link.is_busy) else { return };
        let (session, area) = (Account::session(cx), self.thing.area.to_string());
        self.link = Doing { is_busy: true, is_copied: false };
        self.trouble = None;
        cx.ask(
            async move {
                let address = act(session.clone(), area.clone(), item.clone()).await?;
                Ok::<_, Error>((address, session.sharing(&area, &item).await?))
            },
            |this, answer, cx| {
                this.link.is_busy = false;
                match answer {
                    Ok((address, sharing)) => {
                        this.sharing = Loaded::Ready(sharing);
                        if let Some(address) = address {
                            cx.write_to_clipboard(ClipboardItem::new_string(address));
                            this.say_copied(cx);
                        }
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            },
        )
        .detach();
        cx.notify();
    }

    fn say_copied(&mut self, cx: &mut Context<Self>) {
        self.link.is_copied = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED).await;
            this.update(cx, |this, cx| {
                this.link.is_copied = false;
                cx.notify();
            })
        })
        .detach();
    }
}
