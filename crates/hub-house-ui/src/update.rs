//! New software for the hub's own devices: on the page of one of them, and in a window with all that can get some.

use std::collections::{HashMap, HashSet};

use gpui_kit::prelude::*;
use gpui_kit::{AnimationExt, AnyElement, App, Context, Div, Entity, SharedString, Window, div, px, relative};
use hub_app::{Account, AskHub, failure, keep, words};
use hub_client::protocol::house::{Device, Firmware, UpdateStage, Updating};
use hub_ui::{
    ActiveStyle, Button, Card, Icon, Kind, Link, Notice, Scrolls, StyledText, Tone, close_dialog, details_row,
    dialog_buttons, dialog_content, motion, open_one_beside, progress_ring, row, section_with,
};
use hub_views::house::{about_update, how_far, share_done};
use uuid::Uuid;

use crate::{add::may_add, page::show_details, signs, state::House};

const WIDTH: f32 = 520.;

/// What was asked of the hub from here, for every window that shows updates.
pub struct Updates {
    /// The hub hasn't answered yet.
    asked: HashSet<Uuid>,
    is_checking: bool,
    trouble: HashMap<Uuid, SharedString>,
    /// Why it couldn't look for new ones.
    not_checked: Option<SharedString>,
}

impl Updates {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |_| Self { asked: HashSet::new(), is_checking: false, trouble: HashMap::new(), not_checked: None })
    }

    fn begin(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.ask(id, true, cx);
    }

    fn stop(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.ask(id, false, cx);
    }

    fn ask(&mut self, id: Uuid, begins: bool, cx: &mut Context<Self>) {
        if !self.asked.insert(id) {
            return;
        }
        self.trouble.remove(&id);
        cx.notify();
        let session = Account::session(cx);
        let ask = async move {
            match begins {
                true => session.update_device(id).await,
                false => session.stop_device_update(id).await,
            }
        };
        cx.ask(ask, move |this, answer, cx| {
            this.asked.remove(&id);
            if let Err(error) = answer {
                this.trouble.insert(id, failure(&error, cx));
            }
            cx.notify();
        })
        .detach();
    }

    fn check(&mut self, cx: &mut Context<Self>) {
        if self.is_checking {
            return;
        }
        (self.is_checking, self.not_checked) = (true, None);
        cx.notify();
        let session = Account::session(cx);
        cx.ask(async move { session.check_device_updates().await }, |this, answer, cx| {
            this.is_checking = false;
            this.not_checked = answer.err().map(|error| failure(&error, cx));
            cx.notify();
        })
        .detach();
    }
}

/// The new software that a device can get, or how far it is with it. Nothing if it has the newest.
pub fn banner(id: Uuid, firmware: &Firmware, cx: &mut App) -> Option<AnyElement> {
    let updates = Updates::of(cx);
    let (is_asked, trouble) = {
        let updates = updates.read(cx);
        (updates.asked.contains(&id), updates.trouble.get(&id).cloned())
    };
    let going = firmware.updating.as_ref().filter(|going| !going.stage.is_over());
    let shown = match (going, &firmware.new) {
        (Some(going), _) => progress(id, going, is_asked, updates, cx),
        (None, Some(new)) => {
            let style = cx.style();
            let failed = firmware.updating.as_ref().map(how_far);
            let problem = trouble.or(failed.map(Into::into));
            let label = if problem.is_some() { "Try again" } else { "Update" };
            let update = Button::new("update", label).primary().disabled(is_asked);
            let update = update.on_click(move |_, _, cx| updates.update(cx, |updates, cx| updates.begin(id, cx)));
            let notes = new.notes.clone().filter(|notes| notes.starts_with("https://"));
            let notes = notes.map(|notes| Link::new("notes", "What's new", move |_, _, cx| cx.open_url(&notes)));
            let about = div()
                .flex()
                .flex_wrap()
                .items_baseline()
                .gap_x(px(10.))
                .text_caption(&style)
                .child(about_update(new))
                .children(notes);
            let line = div()
                .flex()
                .items_center()
                .gap(px(14.))
                .child(div().flex_none().child(Icon::Download.size(px(22.)).text_color(style.colors.accent_text)))
                .child(div().flex_1().min_w_0().child(div().text_strong(&style).child("Update available")).child(about))
                .children(may_add(cx).then(|| div().flex_none().child(update)));
            Card::new()
                .child(line)
                .children(problem.map(|problem| Notice::new(Tone::Caution, "Couldn't update the device").text(problem)))
                .into_any_element()
        }
        (None, None) => return None,
    };
    Some(shown)
}

fn progress(id: Uuid, going: &Updating, is_asked: bool, updates: Entity<Updates>, cx: &mut App) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let share = share_done(going);
    let bar = div().h(px(6.)).rounded_full().overflow_hidden().bg(c.control_border).child(
        div().h_full().rounded_full().bg(c.accent).with_spring(
            SharedString::from(format!("update {id}")),
            motion::level(cx).to(share),
            |this, share| this.w(relative(share.clamp(0.02, 1.))),
        ),
    );
    let stop = Button::new("stop", "Cancel").disabled(is_asked);
    let stop = stop.on_click(move |_, _, cx| updates.update(cx, |updates, cx| updates.stop(id, cx)));
    let can_stop = going.stage.can_stop() && may_add(cx);
    // This takes minutes, and nobody has to wait for it.
    let hint = match going.stage {
        UpdateStage::Installs => "Don't disconnect the device from power.",
        _ => "This can take a while. You can close the app.",
    };
    let line = div()
        .flex()
        .items_center()
        .gap(px(14.))
        .child(progress_ring("updating", px(22.), cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().text_strong(&style).child(how_far(going)))
                .child(div().text_caption(&style).child(hint)),
        )
        .children(can_stop.then(|| div().flex_none().child(stop)));
    Card::new().child(line).child(bar).into_any_element()
}

/// Which software a device has, and when the hub last looked for a newer one.
pub fn software(firmware: &Firmware, cx: &mut App) -> Div {
    let updates = Updates::of(cx);
    let (is_checking, trouble) = {
        let updates = updates.read(cx);
        (updates.is_checking, updates.not_checked.clone())
    };
    let style = cx.style();
    let state = match (&firmware.new, firmware.checked) {
        (Some(new), _) => format!("Version {} available", new.version),
        (None, Some(_)) => "Up to date".into(),
        (None, None) => "Not checked yet".into(),
    };
    let checked = firmware.checked.map(|at| details_row("Last checked", words::ago(at), &style));
    let card = Card::new()
        .child(details_row("Version", firmware.version.clone(), &style))
        .child(details_row("Updates", state, &style))
        .children(checked)
        .children(trouble.map(|trouble| Notice::new(Tone::Caution, "Couldn't check for updates").text(trouble)));
    let check = may_add(cx).then(|| check_button("check", is_checking, updates));
    section_with("Software", "", check, cx).child(card)
}

fn check_button(id: &'static str, is_checking: bool, updates: Entity<Updates>) -> Button {
    let words = if is_checking { "Checking" } else { "Check for updates" };
    let check = Button::new(id, words).kind(Kind::Subtle).disabled(is_checking);
    check.on_click(move |_, _, cx| updates.update(cx, Updates::check))
}

/// Opens the window with all devices that can get new software, or the one that is open already.
pub fn open(window: &mut Window, cx: &mut App) {
    open_one_beside("device-updates", "Device updates", px(WIDTH), |_, cx| cx.new(All::new), window, cx);
}

struct All {
    house: Entity<House>,
    updates: Entity<Updates>,
    /// Those that had one while this window was open. One that is done stays here and says so.
    seen: Vec<Uuid>,
}

impl All {
    fn new(cx: &mut Context<Self>) -> Self {
        let (house, updates) = (House::of(cx), Updates::of(cx));
        cx.observe(&house, |_, _, cx| cx.notify()).detach();
        cx.observe(&updates, |_, _, cx| cx.notify()).detach();
        Self { house, updates, seen: Vec::new() }
    }

    fn row(&self, device: &Device, is_first: bool, cx: &mut Context<Self>) -> AnyElement {
        let (id, details) = (device.id, &device.details);
        let updates = self.updates.read(cx);
        let trouble = updates.trouble.get(&id).cloned().or(details.update_problem.clone().map(Into::into));
        let is_asked = updates.asked.contains(&id);
        let text: SharedString = match (&details.update, trouble) {
            _ if details.is_updating => "Updating. Open the device to see the progress".into(),
            (None, _) => "Up to date".into(),
            (Some(_), Some(trouble)) => trouble,
            (Some(version), None) => format!("Version {version}").into(),
        };
        let button = SharedString::from(format!("update {id}"));
        let action = match &details.update {
            _ if details.is_updating || is_asked => {
                progress_ring(SharedString::from(format!("updating {id}")), px(20.), cx).into_any_element()
            }
            Some(_) if may_add(cx) => {
                let label = if details.update_problem.is_some() { "Try again" } else { "Update" };
                let begin = cx.listener(move |this, _, _, cx| {
                    this.updates.update(cx, |updates, cx| updates.begin(id, cx));
                });
                Button::new(button, label).on_click(begin).into_any_element()
            }
            Some(_) => div().into_any_element(),
            None => Icon::Check.size(px(18.)).text_color(cx.style().colors.added).into_any_element(),
        };
        let look = {
            let device = device.clone();
            Button::icon_only(SharedString::from(format!("look {id}")), Icon::Info, "Details")
                .kind(Kind::Subtle)
                .on_click(move |_, window, cx| {
                    show_details(&device, cx);
                    close_dialog(window, cx);
                })
        };
        let front = div().flex().flex_none().justify_center().w(px(24.)).child(signs::icon(device).size(px(20.)));
        row(front, device.name.clone(), text, vec![look.into_any_element(), action], is_first, cx).into_any_element()
    }
}

impl Render for All {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        // A device can have several parts, and they all get it together.
        let mut known = HashSet::new();
        let mut devices = self.house.read(cx).devices().unwrap_or_default();
        devices.retain(|device| device.details.inside.is_some_and(|inside| known.insert(inside)));
        for device in &devices {
            let has_one = device.details.update.is_some() || device.details.is_updating;
            if has_one && !self.seen.contains(&device.id) {
                self.seen.push(device.id);
            }
        }
        devices.retain(|device| self.seen.contains(&device.id));
        let open: Vec<Uuid> = devices
            .iter()
            .filter(|device| device.details.update.is_some() && !device.details.is_updating)
            .map(|device| device.id)
            .collect();
        let rows: Vec<_> = devices.iter().enumerate().map(|(index, one)| self.row(one, index == 0, cx)).collect();
        let (is_checking, trouble) = {
            let updates = self.updates.read(cx);
            (updates.is_checking, updates.not_checked.clone())
        };
        let about = match rows.is_empty() {
            true => "All devices are up to date.",
            false => {
                "Updates come from the manufacturers of the devices. Devices are updated one after another, and \
                 each is offline for a few minutes. Updates can't be undone."
            }
        };
        let close = Button::new("close", "Close");
        let (all, close) = match open.len() > 1 && may_add(cx) {
            true => {
                let all = Button::new("all", "Update all").primary().on_click(cx.listener(move |this, _, _, cx| {
                    this.updates.update(cx, |updates, cx| open.iter().for_each(|id| updates.begin(*id, cx)));
                }));
                (Some(all), close)
            }
            false => (None, close.primary()),
        };
        let close = close.on_click(|_, window, cx| close_dialog(window, cx));
        let check =
            may_add(cx).then(|| check_button("check-all", is_checking, self.updates.clone()).into_any_element());
        let shown = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(about))
            .children((!rows.is_empty()).then(|| Card::new().flush().children(rows)))
            .children(trouble.map(|trouble| Notice::new(Tone::Caution, "Couldn't check for updates").text(trouble)));
        // With one device, its own button does everything.
        let buttons = match all {
            Some(all) => dialog_buttons(all, close, check, cx).into_any_element(),
            None => dialog_buttons(close, div(), check, cx).into_any_element(),
        };
        let content = div().id("updates").min_h_0().scrolls().child(shown);
        dialog_content(div().flex().flex_col().gap(px(8.)).child(content).child(buttons), window, cx)
    }
}
