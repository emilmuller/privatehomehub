//! Writing the system of a hub onto a memory card or a USB stick, see `hub_setup::write_disk`. Where the app can't do that,
//! people use another program.

use std::path::PathBuf;

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, SharedString, Task, Window, div, px};
use hub_app::{Offer, ask_file, online};
use hub_setup::{CardFor, Disk, Error, Writing, forget_image, get_image, write_disk};
use hub_ui::{
    ActiveStyle, Button, FormGroup, FormOption, Icon, Link, Notice, StyledText, Tone, high, motion::Appears,
    progress_ring, share_ring,
};
use tokio::sync::{mpsc::unbounded_channel, oneshot};

use super::{
    Step, Welcome,
    make::sentence,
    view::{GAP, column},
};

const IMAGES: Offer = Offer("File for the card or stick", &["xz"]);

/// What the app knows about writing one.
#[derive(Default)]
pub struct Write {
    /// The cards and sticks in this computer.
    disks: Vec<Disk>,
    chosen: Option<Disk>,
    /// Somebody wants to use another program.
    elsewhere: bool,
    /// There is one that is ready, and somebody wants to replace it.
    again: bool,
    now: Option<Now>,
}

/// One is being written.
struct Now {
    disk: Disk,
    /// Somebody has the file already.
    has_image: bool,
    /// `None` when it is done and Windows is about to show what is on it.
    stage: Option<Writing>,
    _task: Task<()>,
    /// It stops when this goes away.
    _goes_on: oneshot::Sender<()>,
}

impl Write {
    /// True if something else is there than before.
    pub fn found(&mut self, disks: Vec<Disk>) -> bool {
        let has_changed = self.disks != disks;
        self.disks = disks;
        has_changed
    }

    /// Whether the app is the one that writes it.
    pub fn is_ours(&self) -> bool {
        hub_setup::WRITES_DISKS && !self.elsewhere
    }

    /// Whether the page is about writing one, although there may be one that is ready.
    pub fn is_shown(&self, is_ready: bool) -> bool {
        self.is_ours() && (!is_ready || self.again || self.now.is_some())
    }

    /// The name of the one that is being written. Nobody can change anything else then.
    pub fn goes_on(&self) -> Option<SharedString> {
        self.now.as_ref().map(|now| name(&now.disk))
    }

    /// The one that the app has written is there, with everything on it.
    pub fn is_ready(&mut self) {
        if self.now.as_ref().is_some_and(|now| now.stage.is_none()) {
            (self.now, self.again) = (None, false);
        }
    }

    fn fitting(&self, purpose: CardFor) -> impl Iterator<Item = &Disk> {
        // What is sold as 8 or 16 GB has a bit less.
        let least = if purpose == CardFor::Hub { 14_000_000_000 } else { 7_000_000_000 };
        self.disks.iter().filter(move |disk| disk.size >= least)
    }

    /// The one that somebody has picked, or the only one that there is.
    fn disk(&self, purpose: CardFor) -> Option<&Disk> {
        let mut all = self.fitting(purpose);
        let picked = self.chosen.as_ref().and_then(|chosen| self.fitting(purpose).find(|disk| *disk == chosen));
        picked.or_else(|| all.next().filter(|_| all.next().is_none()))
    }
}

/// Such as "SanDisk Ultra".
fn name(disk: &Disk) -> SharedString {
    if disk.name.is_empty() { "Without a name".into() } else { disk.name.clone().into() }
}

/// Such as "32 GB, E:".
fn about(disk: &Disk) -> String {
    let places = disk.places.iter().map(|place| place.display().to_string().trim_end_matches('\\').to_owned());
    std::iter::once(format!("{} GB", (disk.size + 500_000_000) / 1_000_000_000))
        .chain(places)
        .collect::<Vec<_>>()
        .join(", ")
}

impl Welcome {
    /// Replaces everything on the disk that somebody has chosen. Without an image, it gets the one of this version.
    fn write(&mut self, image: Option<PathBuf>, cx: &mut Context<Self>) {
        let Some(disk) = self.write.disk(self.card_for).cloned() else { return };
        self.trouble = None;
        let has_image = image.is_some();
        let (say, mut said) = unbounded_channel();
        let to = disk.clone();
        let (goes_on, stops) = oneshot::channel();
        let written = async move {
            let heard = move |stage| _ = say.send(stage);
            match image {
                Some(image) => write_disk(&image, &to, heard).await,
                None => {
                    let image = get_image(&heard).await?;
                    write_disk(&image, &to, &heard).await?;
                    forget_image(&image);
                    Ok(())
                }
            }
        };
        let written = online(cx, async move {
            tokio::select! {
                written = written => written,
                _ = stops => Ok(()),
            }
        });
        let task = cx.spawn(async move |this, cx| {
            while let Some(stage) = said.recv().await {
                let shown = this.update(cx, |this, cx| {
                    if let Some(now) = &mut this.write.now {
                        now.stage = Some(stage);
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    return;
                }
            }
            let written = written.await;
            let _ = this.update(cx, |this, cx| {
                match written {
                    Ok(()) => this.write.now.iter_mut().for_each(|now| now.stage = None),
                    Err(error) => {
                        this.write.now = None;
                        this.cannot_write(&error, has_image, cx);
                    }
                }
                cx.notify();
            });
        });
        let first = if has_image { Writing::Writing(0.) } else { Writing::Getting(0.) };
        self.write.now = Some(Now { disk, has_image, stage: Some(first), _task: task, _goes_on: goes_on });
        // What was on it is no longer there.
        self.step = Step::Card(None);
        cx.notify();
    }

    fn cannot_write(&mut self, error: &Error, has_image: bool, cx: &mut Context<Self>) {
        tracing::warn!(%error, "the disk could not be written");
        let is_stick = self.card_for == CardFor::InstallingFromStick;
        let words = match error {
            Error::Refused => "Windows needs administrator permission for this. Try again and choose Yes.",
            Error::Release(hub_release::Error::Nothing) if !has_image => {
                "This version has no file for cards and sticks. Choose a file that you have."
            }
            Error::Release(_) if !has_image => {
                "Couldn't download the file. Check this computer's internet connection, or choose a file that you have."
            }
            _ if is_stick => "Couldn't write to the stick.",
            _ => "Couldn't write to the card.",
        };
        let reason = (!matches!(error, Error::Refused)).then(|| sentence(&error.to_string()));
        self.stumble(words, reason, cx);
    }

    /// Lets somebody pick the card or the stick and writes it, or shows how far that is.
    pub(super) fn writing(&self, cx: &mut Context<Self>) -> Div {
        if let Some(now) = &self.write.now {
            return self.write_goes_on(now, cx);
        }
        let style = cx.style();
        let is_stick = self.card_for == CardFor::InstallingFromStick;
        let chosen = self.write.disk(self.card_for);
        let options = self.write.fitting(self.card_for).enumerate().map(|(turn, disk)| {
            let pick = disk.clone();
            FormOption::new(("disk", turn), name(disk)).text(about(disk)).chosen(chosen == Some(disk)).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.write.chosen = Some(pick.clone());
                    cx.notify();
                }),
            )
        });
        let options: Vec<_> = options.collect();
        let words = match (is_stick, self.card_for) {
            (true, _) => "Insert the stick into this computer. It needs at least 8 GB.",
            (_, CardFor::Hub) => "Insert the card into this computer. It needs at least 16 GB.",
            _ => "Insert the card into this computer. It needs at least 8 GB.",
        };
        let list = if options.is_empty() {
            row(progress_ring("disks", px(18.), cx), words, cx).into_any_element()
        } else {
            let title = if is_stick { "USB stick" } else { "microSD card" };
            FormGroup::new().title(title).children(options).into_any_element()
        };
        let warning = chosen.map(|disk| {
            let whole = format!("Everything on {} will be deleted", name(disk));
            Notice::new(Tone::Caution, whole)
                .text("The app writes the hub to it and checks it. This takes about 10 minutes.")
                .appears("warning")
        });
        let write = cx.listener(|this, _, _, cx| this.write(None, cx));
        let label = if is_stick { "Write to stick" } else { "Write to card" };
        let pick = cx.listener(|_, _, window, cx| Self::write_own_file(window, cx));
        let other = cx.listener(|this, _, _, cx| {
            this.write.elsewhere = true;
            cx.notify();
        });
        let links = div()
            .flex()
            .flex_wrap()
            .gap(px(16.))
            .children(chosen.map(|_| Link::new("pick", "Choose a file…", pick)))
            .child(Link::new("other", "Use another program", other));
        column()
            .gap(GAP)
            .text_body(&style)
            .child(list)
            .children(warning)
            .child(Button::new("write", label).primary().large().wide().disabled(chosen.is_none()).on_click(write))
            .child(links)
    }

    /// For somebody who has downloaded or built the file already.
    fn write_own_file(window: &mut Window, cx: &mut Context<Self>) {
        let asked = ask_file("Choose the file for the card or stick", Some(IMAGES), window);
        cx.spawn(async move |this, cx| {
            if let Some(image) = asked.await {
                let _ = this.update(cx, |this, cx| this.write(Some(image), cx));
            }
        })
        .detach();
    }

    fn write_goes_on(&self, now: &Now, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let at = match now.stage {
            Some(Writing::Getting(_)) => 0,
            Some(Writing::Writing(_)) => 1,
            Some(Writing::Checking(_)) => 2,
            None => 3,
        };
        let share = match now.stage {
            Some(Writing::Getting(share) | Writing::Writing(share) | Writing::Checking(share)) => share,
            None => 0.,
        };
        let parts = [
            (!now.has_image).then(|| "Download the file".to_owned()),
            Some(format!("Write it to {}", name(&now.disk))),
            Some("Check what was written".into()),
            Some("Prepare it for your hub".into()),
        ];
        let parts = parts.into_iter().enumerate().filter_map(|(turn, words)| Some((turn, words?)));
        let parts = parts.map(|(turn, words)| {
            let size = px(20.);
            let front = if turn < at {
                Icon::Check.size(size).text_color(style.colors.accent_text).into_any_element()
            } else if turn > at {
                let dot = div().size(px(6.)).rounded_full().bg(style.colors.divider);
                div().flex().items_center().justify_center().size(size).child(dot).into_any_element()
            } else if at < 3 {
                share_ring(share, size, style.colors.accent_text).into_any_element()
            } else {
                progress_ring(("part", turn), size, cx).into_any_element()
            };
            let percent = (turn == at && at < 3).then(|| format!("{}%", (share * 100.) as u32));
            row(front, words, cx)
                .when(turn > at, |this| this.text_color(style.colors.text_secondary))
                .children(percent.map(|percent| div().text_color(style.colors.text_secondary).child(percent)))
                .appears(("part", turn))
        });
        let is_stick = self.card_for == CardFor::InstallingFromStick;
        let (remove, again) = if is_stick {
            ("Don't remove the stick.", "If this takes longer than a minute, remove the stick and insert it again.")
        } else {
            ("Don't remove the card.", "If this takes longer than a minute, remove the card and insert it again.")
        };
        let stop = cx.listener(|this, _, _, cx| {
            this.write.now = None;
            cx.notify();
        });
        column()
            .gap(GAP)
            .child(div().flex().flex_col().gap(px(10.)).children(parts))
            .child(div().text_caption(&style).child(if at < 3 { remove } else { again }))
            .child(Button::new("stop", "Cancel").large().wide().on_click(stop))
    }

    /// For a card or a stick that is ready.
    pub(super) fn write_again_link(&self, cx: &mut Context<Self>) -> Option<Link> {
        let again = cx.listener(|this, _, _, cx| {
            this.write.again = true;
            cx.notify();
        });
        self.write.is_ours().then(|| Link::new("again", "Write it again", again))
    }

    /// For somebody who wanted to use another program.
    pub(super) fn write_here_link(&self, cx: &mut Context<Self>) -> Option<Link> {
        let back = cx.listener(|this, _, _, cx| {
            this.write.elsewhere = false;
            cx.notify();
        });
        (hub_setup::WRITES_DISKS && self.write.elsewhere).then(|| Link::new("here", "Let this app write it", back))
    }
}

fn row(front: impl IntoElement, words: impl Into<SharedString>, cx: &Context<Welcome>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .min_h(high(24.))
        .text_body(&cx.style())
        .child(front)
        .child(div().flex_1().min_w_0().child(words.into()))
}
