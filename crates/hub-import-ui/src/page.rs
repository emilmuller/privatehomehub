use std::{collections::HashSet, sync::Arc};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, ExternalPaths, Hsla, Pixels, Window, div, px, relative};
use hub_app::{Loaded, go_to, keep, words};
use hub_client::protocol::sources::{SOURCES, Source};
use hub_files_ui::show_only;
use hub_import::{GUIDES, Guide, Outcome, Progress, State};
use hub_ui::{
    ActiveStyle, Button, Card, Icon, Kind, Notice, StyledText, Tone, motion::Rise, page, paper, progress_ring, row,
    smooth,
};
use uuid::Uuid;

use crate::{
    BRING, connect, found, guide,
    importer::{Importer, Now, ask, how_far, share, summary},
};

/// The guide for whatever has no guide of its own. The place to drop things says all of it.
const ANYTHING: &str = "files";

/// Between the parts of the page.
const GAP: Pixels = px(16.);

pub struct Bring {
    importer: Entity<Importer>,
    pub sources: Loaded<Vec<Source>>,
    pub connections: connect::Connections,
}

impl Bring {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let importer = keep(cx, Importer::new);
        cx.observe(&importer, |_, _, cx| cx.notify()).detach();
        Loaded::follow(
            cx,
            &[SOURCES],
            |this: &mut Self| &mut this.sources,
            |session| async move { session.sources().await },
        );
        Self { importer, sources: Loaded::Loading, connections: connect::Connections::default() }
    }

    /// The one large place for everything that is a file.
    fn drop_here(&self, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let radius = style.metrics.card_radius;
        let importer = self.importer.clone();
        let (glow, line) = (c.selected, c.selected_border);
        let buttons = div()
            .flex()
            .gap(px(8.))
            .pt(px(10.))
            .child(
                Button::new("files", "Choose files")
                    .primary()
                    .icon(Icon::File)
                    .on_click(|_, window, cx| ask(false, window, cx)),
            )
            .child(
                Button::new("folder", "Choose a folder")
                    .icon(Icon::Folder)
                    .on_click(|_, window, cx| ask(true, window, cx)),
            );
        div()
            .relative()
            .rounded(radius)
            .child(paper(radius))
            .child(
                div()
                    .id("drop-here")
                    .relative()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .px(px(24.))
                    .py(px(34.))
                    .rounded(radius)
                    .border_2()
                    .border_color(Hsla { a: 0., ..line })
                    .drag_over::<ExternalPaths>(move |this, _, _, _| this.bg(glow).border_color(line))
                    .on_drop(move |paths: &ExternalPaths, _, cx| {
                        let paths = paths.paths().to_vec();
                        importer.update(cx, |importer, cx| importer.add(paths, cx));
                    })
                    .child(BRING.icon.size(px(48.)))
                    .child(div().pt(px(6.)).text_title(&style).child("Drop it here"))
                    .child(div().max_w(px(500.)).text_center().text_body(&style).text_color(c.text_secondary).child(
                        "Folders full of photos, zip files just as you downloaded them, calendars and chats. \
                                 The hub finds out what is what, and nothing comes twice.",
                    ))
                    .child(buttons),
            )
            .into_any_element()
    }

    fn services(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let guides = GUIDES.iter().filter(|guide| guide.id != ANYTHING).map(|guide: &'static Guide| {
            let open =
                Button::new(guide.id, "Show me how").on_click(move |_, window, cx| guide::show(guide, window, cx));
            (icon(guide.id), guide.name, guide.brings, open)
        });
        let immich = Button::new("immich", "Connect").on_click(|_, window, cx| connect::ask(window, cx));
        let immich =
            (Icon::Server, "Immich", "Everything comes over by itself, and new photos can keep coming", immich);
        let rows = guides.chain([immich]).enumerate().map(|(index, (icon, name, brings, open))| {
            let front = icon.size(px(24.)).text_color(style.colors.accent_text);
            row(front, name, brings, vec![open.into_any_element()], index == 0, cx)
        });
        let rows: Vec<_> = rows.collect();
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(div().pt(px(8.)).text_subtitle(&style).child("Where are your things now?"))
            .child(Card::new().flush().children(rows))
            .into_any_element()
    }

    fn going(&self, progress: &Progress, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let waits = progress.state == State::Waiting;
        let bar = div().h_full().rounded_full().bg(if waits { c.waiting } else { c.accent });
        let importer = self.importer.clone();
        Card::new()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .child(match waits {
                        true => Icon::Clock.size(px(22.)).text_color(c.waiting_text).into_any_element(),
                        false => progress_ring("bringing", px(22.), cx).into_any_element(),
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_subtitle(&style).child(how_far(progress)))
                            .child(div().text_caption(&style).truncate().child(match progress.now.is_empty() {
                                true => " ".to_owned(),
                                false => progress.now.clone(),
                            })),
                    )
                    .child(
                        Button::new("stop", "Stop")
                            .on_click(move |_, _, cx| importer.update(cx, |importer, cx| importer.stop(cx))),
                    ),
            )
            .child(
                div()
                    .h(px(6.))
                    .rounded_full()
                    .bg(c.control_border)
                    .child(bar.w(relative(share(progress).clamp(0.01, 1.)))),
            )
            .child(div().text_caption(&style).child(
                "You can do other things in the meantime. If the computer is turned off, it goes on the next time.",
            ))
            .into_any_element()
    }

    fn done(&self, outcome: &Outcome, photos: &Arc<HashSet<Uuid>>, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let mut places = Vec::new();
        if outcome.photos > 0 {
            let photos = photos.clone();
            let open = Button::new("photos", "See your photos").primary();
            // The newest ones may be others.
            places.push(open.on_click(move |_, _, cx| show_only("What you brought along", photos.clone(), cx)));
        }
        for (has, name, section) in [
            (outcome.events > 0, "See your calendar", "calendar"),
            (outcome.messages > 0, "See your chats", "messages"),
        ] {
            if has {
                let open = Button::new(section, name).on_click(move |_, _, cx| go_to(section, cx));
                places.push(if places.is_empty() { open.primary() } else { open });
            }
        }
        let deleted = (outcome.deleted > 0).then(|| {
            let count = words::many(outcome.deleted, "photo that you deleted", "photos that you deleted");
            div().text_caption(&style).child(format!("{count} here before stay deleted."))
        });
        let importer = self.importer.clone();
        let again = Button::new("again", "Bring something else")
            .kind(Kind::Subtle)
            .on_click(move |_, _, cx| importer.update(cx, |importer, cx| importer.stop(cx)));
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                div()
                    .child(
                        Card::new()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(14.))
                                    .child(Icon::Success.size(px(26.)).text_color(c.accent_text))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .child(div().text_subtitle(&style).child("Everything is here"))
                                            .child(
                                                div()
                                                    .text_body(&style)
                                                    .text_color(c.text_secondary)
                                                    .child(summary(outcome)),
                                            )
                                            .children(deleted),
                                    ),
                            )
                            .child(div().flex().gap(px(8.)).children(places).child(again)),
                    )
                    .rise("done", 0),
            )
            .children(found::trouble("did not make it", &outcome.failed))
            .into_any_element()
    }
}

fn icon(guide: &str) -> Icon {
    match guide {
        "google-photos" => Icon::Photos,
        "google-calendar" => Icon::Calendar,
        "whatsapp" => Icon::Named("messages"),
        _ => Icon::Folder,
    }
}

impl Render for Bring {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let importer = self.importer.read(cx);
        let (files, is_calm) = match &importer.now {
            Now::Nothing => (self.drop_here(cx), true),
            Now::Looking => {
                let looking = Card::new().child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(14.))
                        .child(progress_ring("looking", px(22.), cx))
                        .child(div().text_subtitle(&style).child("Looking at what is inside")),
                );
                (looking.into_any_element(), false)
            }
            Now::Found { found, choices, albums } => (found::show(found, choices, *albums, &self.importer, cx), false),
            Now::Going(progress) => (self.going(progress, cx), false),
            Now::Done { outcome, photos } => (self.done(outcome, photos, cx), false),
            Now::Lost(paths) => {
                let names: Vec<_> = paths.iter().take(3).map(|path| path.display().to_string()).collect();
                let forget = self.importer.clone();
                let notice = Notice::new(Tone::Caution, "Something was not finished")
                    .text(format!(
                        "What you chose is not there any more: {}. If it is on a disk, connect it and open the app again.",
                        names.join(", ")
                    ))
                    .child(div().flex().pt(px(6.)).child(
                        Button::new("forget", "Forget about it")
                            .on_click(move |_, _, cx| forget.update(cx, |importer, cx| importer.stop(cx))),
                    ));
                let both = div().flex().flex_col().gap(px(16.)).child(notice).child(self.drop_here(cx));
                (both.into_any_element(), true)
            }
        };
        let trouble =
            importer.trouble.clone().map(|words| Notice::new(Tone::Critical, "That did not work").text(words));
        let connections = self.connections(cx);
        let body = div()
            .flex()
            .flex_col()
            .gap(GAP)
            .text_color(style.colors.text)
            .child(smooth("trouble").in_gap(GAP).children(trouble))
            .child(smooth("files").child(files))
            .child(smooth("connections").in_gap(GAP).children(connections))
            .child(smooth("services").in_gap(GAP).children(is_calm.then(|| self.services(cx))));
        page(
            "bring",
            BRING.name,
            "Photos, calendars and chats from where you kept them until now. They are only yours, until you share them.",
            body,
            cx,
        )
    }
}
