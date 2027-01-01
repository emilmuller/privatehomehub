use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, Pixels, Window, div, px, relative};
use hub_app::keep;
use hub_export::{Outcome, Progress};
use hub_ui::{
    ActiveStyle, Button, CARD_EDGE, Card, Icon, Notice, StyledText, Tone, on_off, page, progress_ring, row, row_icon,
    smooth,
};
use std::path::Path;

use crate::{
    EXPORT,
    exporter::{Exporter, Now, ask, how_far},
};

/// Between the parts of the page.
const GAP: Pixels = px(16.);

/// What is in the copy, and as what.
const WHAT: [(Icon, &str, &str); 11] = [
    (Icon::Photos, "Photos, videos and files", "In the same folders as here"),
    (Icon::Calendar, "Calendars", "Calendar files (.ics)"),
    (Icon::Phone, "Contacts", "vCard files (.vcf)"),
    (Icon::Named("list"), "Lists, projects and other data", "Tables for any spreadsheet (.csv)"),
    (Icon::Named("messages"), "Messages", "Text files, with the photos and files that were sent"),
    (Icon::Assistant, "Chats with the assistant", "Text files (.md)"),
    (Icon::Clock, "Scheduled tasks", "A text file (.md)"),
    (Icon::Named("book"), "Wiki", "Text files (.md), with links and sources"),
    (Icon::Idea, "Instructions and skills", "Text files (.md), with a folder and a SKILL.md for each skill"),
    (Icon::Named("mail"), "Labels, rules and templates for email", "A text file (.md)"),
    (Icon::Named("posts"), "Posts and notes", "Text files (.md), with photos, hearts and comments"),
];

pub struct Page {
    exporter: Entity<Exporter>,
}

impl Page {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let exporter = keep(cx, Exporter::new);
        cx.observe(&exporter, |_, _, cx| cx.notify()).detach();
        Self { exporter }
    }

    fn ready(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let shared = self.exporter.read(cx).shared;
        let rows = WHAT.into_iter().enumerate().map(|(index, (icon, name, how))| {
            let front = row_icon(icon, cx);
            row(front, name, how, Vec::new(), index == 0, cx)
        });
        let rows: Vec<_> = rows.collect();
        let exporter = self.exporter.clone();
        let turn = on_off("shared", "Include what everyone at home shares", shared, cx, move |on, _, cx| {
            exporter.update(cx, |exporter, cx| {
                exporter.shared = on;
                cx.notify();
            });
        });
        let everyone = row(
            row_icon(Icon::People, cx),
            "Include what everyone at home shares",
            "Otherwise only what's private to you",
            vec![turn.into_any_element()],
            true,
            cx,
        );
        let save =
            Button::new("export", "Export").primary().icon(Icon::Download).on_click(|_, window, cx| ask(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(GAP)
            .child(Card::new().flush().children(rows))
            .child(Card::new().flush().child(everyone))
            .child(div().px(CARD_EDGE).text_caption(&style).text_color(style.colors.text_secondary).child(
                "You can import the export into another hub. Not included: connected accounts and homes, groups and \
                 settings. Email stays with your email provider. The files aren't encrypted, so save them somewhere \
                 safe.",
            ))
            .child(div().flex().child(save))
            .into_any_element()
    }

    fn going(&self, progress: Option<Progress>, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let exporter = self.exporter.clone();
        let bar = progress.and_then(|progress| progress.share()).map(|share| {
            div()
                .h(px(6.))
                .rounded_full()
                .bg(c.control_border)
                .child(div().h_full().rounded_full().bg(c.accent).w(relative(share.clamp(0.02, 1.))))
        });
        Card::new()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .child(progress_ring("exporting", px(22.), cx))
                    .child(div().flex_1().min_w_0().text_subtitle(&style).child(how_far(progress)))
                    .child(
                        Button::new("stop", "Stop")
                            .on_click(move |_, _, cx| exporter.update(cx, |exporter, cx| exporter.stop(cx))),
                    ),
            )
            .children(bar)
            .into_any_element()
    }

    fn done(&self, outcome: &Outcome, folder: &Path, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let exporter = self.exporter.clone();
        let shown = folder.to_owned();
        let left_out = (!outcome.left_out.is_empty()).then(|| {
            let names: Vec<_> = outcome.left_out.iter().take(5).cloned().collect();
            Notice::new(Tone::Caution, "Some files couldn't be saved")
                .text(format!("{}. Export to the same folder again to save what's missing.", names.join(", ")))
        });
        div()
            .flex()
            .flex_col()
            .gap(GAP)
            .child(
                Card::new()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(14.))
                            .child(Icon::Success.size(px(24.)).text_color(style.colors.accent_text))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(div().text_subtitle(&style).child(outcome.in_words()))
                                    .child(div().text_caption(&style).truncate().child(folder.display().to_string())),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(
                                Button::new("show", "Show in folder")
                                    .primary()
                                    .icon(Icon::Folder)
                                    .on_click(move |_, _, cx| cx.reveal_path(&shown)),
                            )
                            .child(
                                Button::new("close", "Close")
                                    .on_click(move |_, _, cx| exporter.update(cx, |exporter, cx| exporter.stop(cx))),
                            ),
                    ),
            )
            .children(left_out)
            .into_any_element()
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let exporter = self.exporter.read(cx);
        let trouble =
            exporter.trouble.clone().map(|words| Notice::new(Tone::Critical, "The export stopped").text(words));
        let content = match &exporter.now {
            Now::Nothing => self.ready(cx),
            Now::Going(progress) => self.going(*progress, cx),
            Now::Done { outcome, folder } => self.done(outcome, folder, cx),
        };
        let body = div()
            .flex()
            .flex_col()
            .gap(GAP)
            .text_color(style.colors.text)
            .child(smooth("trouble").in_gap(GAP).children(trouble))
            .child(smooth("export").child(content));
        page("export", EXPORT.name, "Save a copy of everything that's yours as files on this computer.", body, cx)
    }
}
