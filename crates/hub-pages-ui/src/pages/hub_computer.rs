use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Hsla, PathBuilder, Task, Window, canvas, div, point, px};
use hub_app::{Loaded, Part, Section, Seen};
use hub_client::protocol::machine::{LogPart, Machine};
use hub_ui::{
    ActiveStyle, Card, DetailRows, Details, Icon, Notice, Tone, leads_to, page, region, row, row_icon, share_ring,
    smooth,
};
use hub_views::machine::{self as words, Share};
use jiff::ZonedDateTime;

use super::hub_logs;

/// As often as the hub looks itself.
const EVERY: Duration = Duration::from_secs(10);

pub const HUB_COMPUTER: Section =
    Section::new("hub-computer", "Hub computer", Icon::Named("computer"), |_, cx| cx.new(HubComputer::new).into())
        .seen(Seen::App)
        .setting()
        .for_administrators()
        .also("server, processor, cpu, memory, ram, storage, disk full, temperature, slow, hot, uptime, hub-datamaskin")
        .parts(&[
            Part::of("Processor", Icon::Chip),
            Part::of("Storage", Icon::Disk),
            Part::of("Usage by program", Icon::Chip),
            Part::of("Logs", Icon::Named("notes")),
        ]);

/// How the computer is doing that the hub runs on. Often nobody sits at it, so this is the only place to see it.
pub struct HubComputer {
    machine: Loaded<Machine>,
    _looks: Task<()>,
}

impl HubComputer {
    fn new(cx: &mut Context<Self>) -> Self {
        let fetch =
            Loaded::fetcher(|this: &mut Self| &mut this.machine, |session| async move { session.hub_computer().await });
        fetch(cx);
        let looks = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(EVERY).await;
                if this.update(cx, |_, cx| fetch(cx)).is_err() {
                    return;
                }
            }
        });
        Self { machine: Loaded::Loading, _looks: looks }
    }

    fn computer(machine: &Machine, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let now = ZonedDateTime::now();
        let (title, about) = words::about(machine, &now, &region());
        let share = |share: Share| {
            let color = if share.is_bad { style.colors.waiting_text } else { style.colors.accent_text };
            let day = (share.day.len() > 1).then(|| line(share.day, color).into_any_element());
            let ring =
                div().flex().flex_none().justify_center().w(px(24.)).child(share_ring(share.used, px(20.), color));
            row(ring, share.title, share.words, day.into_iter().collect(), false, cx)
        };
        let heat = words::heat(machine, &region()).map(|(words, is_hot)| {
            let icon = row_icon(Icon::Named("temperature"), cx)
                .when(is_hot, |this| this.text_color(style.colors.waiting_text));
            row(icon, "Temperature", words, Vec::new(), false, cx)
        });
        let parts: Vec<_> = machine.logs.iter().copied().filter(|part| *part != LogPart::Other).collect();
        let logs = (!parts.is_empty()).then(|| {
            let words = "What the programs of your hub have written down in the last 14 days. Helps to find out why \
                something didn't work.";
            let row = row(row_icon(Icon::Named("notes"), cx), "Logs", words, Vec::new(), false, cx);
            leads_to(row, "logs", "Logs", move |_, window, cx| hub_logs::open(parts.clone(), window, cx), cx)
        });
        let uses = words::uses(machine);
        let by_program = (!uses.is_empty()).then(|| {
            let rows = uses.into_iter().fold(DetailRows::new(), |rows, (name, words)| rows.lines(name, words));
            Details::new("uses", rows.lines("Period", ["Average of the last 5 minutes."])).named("Usage by program")
        });
        let troubles =
            words::troubles(machine).into_iter().map(|(title, words)| Notice::new(Tone::Caution, title).text(words));
        div().flex().flex_col().gap(px(16.)).child(smooth("trouble").in_gap(px(16.)).children(troubles)).child(
            Card::new()
                .flush()
                .child(row(row_icon(Icon::Named("computer"), cx), title, about, Vec::new(), true, cx))
                .children(words::shares(machine).into_iter().map(share))
                .children(heat)
                .children(logs)
                .children(by_program),
        )
    }
}

/// How it was during the last day, from nothing at the bottom to everything at the top.
fn line(day: Vec<f32>, color: Hsla) -> Div {
    let drawn = canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let step = bounds.size.width / (day.len() - 1) as f32;
            let at = |(turn, share): (usize, &f32)| {
                bounds.origin + point(step * turn as f32, bounds.size.height * (1. - share.clamp(0., 1.)))
            };
            let mut points = day.iter().enumerate().map(at);
            let Some(first) = points.next() else { return };
            let mut line = PathBuilder::stroke(px(1.5));
            line.move_to(first);
            points.for_each(|point| line.line_to(point));
            if let Ok(line) = line.build() {
                window.paint_path(line, color);
            }
        },
    );
    div().w(px(160.)).h(px(28.)).child(drawn.size_full())
}

impl Render for HubComputer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let machine = match &self.machine {
            Loaded::Ready(machine) => Self::computer(&machine.clone(), cx).into_any_element(),
            waiting => waiting.show(cx, |_| div().into_any_element()),
        };
        page(
            "hub-computer",
            "Hub computer",
            "The computer that your hub runs on. Updates every 10 seconds.",
            machine,
            cx,
        )
    }
}
