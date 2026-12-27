//! What goes out below the text without anybody writing it: the signature, and the mail that this answers or passes on.
//! Whoever writes sees both before they send it, exactly as they go out, and can leave them out.

use hub_app::words::day;
use hub_ui::fold_arrow;
use hub_views::mail::links::Sender;

use super::*;
use crate::designed::{Designed, Did};

impl Composer {
    /// The mail below the text looks the way whoever gets it will see it.
    fn show_original(&mut self, cx: &mut Context<Self>) {
        self.shows_original = !self.shows_original;
        cx.notify();
        let Some(original) = self.draft.original.as_ref().filter(|_| self.original.is_none()) else { return };
        let sender = Sender::unknown(original.from.as_ref());
        let is_designed = original.is_designed;
        let page = cx.new(|cx| Designed::below(self.draft.id, is_designed, sender, cx));
        cx.subscribe(&page, |this, _, did: &Did, cx| {
            if let Did::Failed = did {
                this.is_original_missing = true;
            }
            cx.notify();
        })
        .detach();
        self.original = Some(page);
    }

    pub(super) fn signature(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mailbox = self.post.read(cx).mailbox(self.draft.content.mailbox)?;
        let signature = hub_format::to_plain(mailbox.details.signature.trim());
        if signature.is_empty() || !self.draft.content.signs || self.draft.content.is_for_calendars() {
            return None;
        }
        let style = cx.style();
        let words = div()
            .flex_1()
            .min_w_0()
            .text_reading(&style)
            .text_color(style.colors.text_secondary)
            .child(SharedString::from(signature));
        let remove = Button::icon_only("no-signature", Icon::Close, "Remove signature").small().on_click(cx.listener(
            |this, _, _, cx| {
                this.draft.content.signs = false;
                this.save_soon(cx);
            },
        ));
        // Its button stands exactly above the one of the card below.
        Some(div().flex().items_start().gap(px(8.)).pr(px(7.)).child(words).child(remove).into_any_element())
    }

    pub(super) fn original(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let content = &self.draft.content;
        let original = self.draft.original.as_ref().filter(|_| content.quotes && !content.is_for_calendars())?;
        let style = cx.style();
        let c = &style.colors;
        let is_open = self.shows_original;
        let title = if original.is_passed_on { "Forwarded email" } else { "Original email" };
        let from = original.from.as_ref().map(|from| from.called().to_owned());
        let about: Vec<_> = from.into_iter().chain(original.at.map(day)).collect();
        let head = div()
            .id("original-head")
            .role(Role::Button)
            .aria_label(title)
            .aria_expanded(is_open)
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(8.))
            .cursor_pointer()
            .reachable(cx)
            .on_click(cx.listener(|this, _, _, cx| this.show_original(cx)))
            .child(fold_arrow(is_open, px(12.), cx))
            .child(div().flex_none().text_body(&style).child(title))
            .child(div().min_w_0().truncate().text_caption(&style).child(about.join(" · ")));
        let remove = Button::icon_only("no-original", Icon::Close, "Remove original email").small().on_click(
            cx.listener(|this, _, _, cx| {
                this.draft.content.quotes = false;
                this.save_soon(cx);
            }),
        );
        let page = match &self.original {
            Some(_) if self.is_original_missing => {
                let words = "The original email can't be shown right now.";
                Some(div().text_caption(&style).child(words).into_any_element())
            }
            page => page.clone().map(IntoElement::into_any_element),
        };
        let page = page.map(|page| div().px(px(12.)).pt(px(4.)).pb(px(12.)).child(page));
        let card = div()
            .flex()
            .flex_col()
            .rounded(style.metrics.card_radius)
            .border_1()
            .border_color(c.edge)
            .child(div().flex().items_center().gap(px(8.)).pl(px(12.)).pr(px(6.)).py(px(6.)).child(head).child(remove))
            .child(smooth("original-page").folded(!is_open).children(page));
        Some(card.into_any_element())
    }

    /// Brings back what somebody left out.
    pub(super) fn left_out(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let content = &self.draft.content;
        let mailbox = self.post.read(cx).mailbox(content.mailbox);
        let has_signature = mailbox.is_some_and(|mailbox| !mailbox.details.signature.trim().is_empty());
        if content.answer.is_some() {
            return None;
        }
        if content.tells.is_some() {
            let words = "The hub adds the event's title, time, location, notes and guests when it sends this email.";
            let style = cx.style();
            let icon = Icon::Calendar.size(px(16.)).flex_none().text_color(style.colors.text_secondary);
            let line = div().flex().items_center().gap(px(8.)).child(icon);
            return Some(line.child(div().text_caption(&style).child(words)).into_any_element());
        }
        let sign = (has_signature && !content.signs).then(|| {
            Button::new("sign", "Add signature").kind(Kind::Subtle).icon(Icon::Add).on_click(cx.listener(
                |this, _, _, cx| {
                    this.draft.content.signs = true;
                    this.save_soon(cx);
                },
            ))
        });
        let quote = (self.draft.original.is_some() && !content.quotes).then(|| {
            Button::new("quote", "Include original email").kind(Kind::Subtle).icon(Icon::Add).on_click(cx.listener(
                |this, _, _, cx| {
                    this.draft.content.quotes = true;
                    this.save_soon(cx);
                },
            ))
        });
        let buttons: Vec<_> = sign.into_iter().chain(quote).collect();
        if buttons.is_empty() {
            return None;
        }
        // The icons stand exactly below the text.
        let buttons = div().flex().flex_wrap().gap(px(4.)).ml(-Button::EDGE).children(buttons);
        Some(buttons.into_any_element())
    }
}
