//! What somebody sees who has no mailbox yet.

use hub_client::protocol::accounts::Part;

use super::*;

/// What this is good for, with the services somebody may have.
pub struct Welcome {
    services: Loaded<Vec<Service>>,
}

impl Welcome {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        let session = Account::session(cx);
        let services = async move { session.account_services_for(&[Part::Mail]).await };
        Loaded::fetch(cx, |this: &mut Self| &mut this.services, services);
        Self { services: Loaded::Loading }
    }
}

impl Render for Welcome {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let services = self.services.ready().cloned().unwrap_or_default();
        let pick = |service: &Service, window: &mut Window, cx: &mut App| add_mailbox_at(service.clone(), window, cx);
        div().size_full().flex().items_center().justify_center().p(PAGE_EDGE).child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(14.))
                .max_w(px(500.))
                .text_center()
                .child(ENVELOPE.size(px(76.)))
                .child(div().text_title(&style).child("Your email, sorted for you"))
                .child(div().text_body(&style).text_color(c.text_secondary).child(
                    "Add your mailbox. Your assistant separates newsletters from personal mail, summarizes messages \
                     and helps you write replies.",
                ))
                .child(div().pt(px(10.)).w(px(470.)).child(service_tiles(&services, pick, cx)))
                .child(
                    div().pt(px(6.)).child(
                        Button::new("add", "Add mailbox")
                            .primary()
                            .large()
                            .on_click(|_, window, cx| add_mailbox(window, cx)),
                    ),
                )
                .child(
                    div().flex().items_center().gap(px(8.)).child(Icon::Lock.size(px(14.))).child(
                        div()
                            .text_caption(&style)
                            .child("Nobody else at home can see your mail, not even through the assistant."),
                    ),
                )
                .appears("welcome"),
        )
    }
}
