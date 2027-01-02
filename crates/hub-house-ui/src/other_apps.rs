//! Apple Home, Google Home, Alexa and other apps that use what is in the hub: which ones there are, how to add one, and
//! what they see.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, Entity, SharedString, Window, div, px};
use hub_app::{Account, AskHub, Loaded, could_not_load, failure};
use hub_client::protocol::house::{ChangeOtherApps, Device, Invitation, OTHER_APPS as TOPIC, OtherApp, OtherApps};
use hub_ui::{
    ActiveStyle, Button, FormGroup, FormOption, Icon, Kind, Notice, StyledText, Sure, Tone, close_dialog, dialog_buttons,
    dialog_content, form_block, form_item, form_row, on_off, open_dialog, progress_ring,
};
use jiff::Timestamp;

use crate::{
    add::{code_for_another_app, it_worked, may_add},
    arrange::named,
    signs,
    state::House,
};

pub const OTHER_APPS: &str = "Other apps";
const WIDTH: f32 = 440.;
/// So many that can't be used there are named.
const NAMED: usize = 4;

/// Whoever may add devices may also let others use them.
pub fn may_see(cx: &mut App) -> bool {
    may_add(cx) && House::of(cx).read(cx).devices().is_some_and(|all| !all.is_empty())
}

pub fn open(window: &mut Window, cx: &mut App) {
    open_dialog(OTHER_APPS, px(WIDTH), |_, cx| cx.new(Others::new), window, cx);
}

fn name_of(app: &OtherApp) -> &'static str {
    app.name().unwrap_or("Another app")
}

/// With which one app can be added.
struct Code {
    invitation: Invitation,
    /// The numbers of those that were there before.
    known: Vec<u8>,
}

struct Others {
    house: Entity<House>,
    now: Loaded<OtherApps>,
    code: Option<Code>,
    /// Somebody has asked for a code, and it isn't there yet.
    asks: bool,
    trouble: Option<SharedString>,
}

impl Others {
    fn new(cx: &mut Context<Self>) -> Self {
        let house = House::of(cx);
        cx.observe(&house, |_, _, cx| cx.notify()).detach();
        Loaded::follow(cx, &[TOPIC], |this: &mut Self| &mut this.now, |session| async move { session.other_apps().await });
        Self { house, now: Loaded::Loading, code: None, asks: false, trouble: None }
    }

    fn change(&mut self, change: ChangeOtherApps, cx: &mut Context<Self>) {
        if let Loaded::Ready(now) = &mut self.now {
            // What somebody clicks is different at once.
            now.is_on = change.is_on.unwrap_or(now.is_on);
            now.devices.retain(|id| !change.hide.contains(id));
            now.devices.extend(&change.show);
            now.apps.retain(|app| Some(app.number) != change.remove);
        }
        self.trouble = None;
        cx.notify();
        let session = Account::session(cx);
        cx.ask(async move { session.change_other_apps(&change).await }, |this, answer, cx| {
            this.asks = false;
            match answer {
                Ok(mut now) => {
                    let known = now.apps.iter().map(|app| app.number).collect();
                    let code = now.invitation.take().map(|invitation| Code { invitation, known });
                    this.code = code.or(this.code.take());
                    this.now = Loaded::Ready(now);
                }
                Err(error) => {
                    this.trouble = Some(failure(&error, cx));
                    // It isn't as it was shown.
                    let session = Account::session(cx);
                    Loaded::fetch(cx, |this| &mut this.now, async move { session.other_apps().await });
                }
            }
            cx.notify();
        })
        .detach();
    }

    fn ask_for_code(&mut self, cx: &mut Context<Self>) {
        self.asks = true;
        self.change(ChangeOtherApps { invite: Some(true), ..ChangeOtherApps::default() }, cx);
    }

    /// Nobody can add one with it any more.
    fn close_code(&mut self, cx: &mut Context<Self>) {
        if self.code.take().is_some() {
            self.change(ChangeOtherApps { invite: Some(false), ..ChangeOtherApps::default() }, cx);
        }
    }

    fn app(&self, app: &OtherApp, cx: &mut Context<Self>) -> AnyElement {
        let (number, name) = (app.number, name_of(app));
        let remove = Button::new(("remove", usize::from(number)), "Remove").kind(Kind::Subtle);
        let remove = remove.on_click(cx.listener(move |_, _, window, cx| {
            let act = move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                this.change(ChangeOtherApps { remove: Some(number), ..ChangeOtherApps::default() }, cx);
            };
            let words = "It can't see or control your devices any more. To use it again, add the hub there again.";
            Sure::lose(format!("Remove {name}?"), words, "Remove", Sure::then(act, window, cx), window, cx);
        }));
        let home = app.home.clone().unwrap_or_default();
        form_item(Icon::Named("apps").size(px(24.)), name, home, cx).child(remove).into_any_element()
    }

    fn device(&self, device: &Device, is_there: bool, cx: &mut Context<Self>) -> FormOption {
        let id = device.id;
        let option = FormOption::new(named("device", id), device.name.clone())
            .picture(signs::icon(device).size(px(20.)).flex_none())
            .ticked(is_there)
            .on_click(cx.listener(move |this, _, _, cx| {
                let (show, hide) = if is_there { (vec![], vec![id]) } else { (vec![id], vec![]) };
                this.change(ChangeOtherApps { show, hide, ..ChangeOtherApps::default() }, cx);
            }));
        match self.house.read(cx).room_of(device) {
            Some(room) => option.text(room),
            None => option,
        }
    }

    /// Every device that could be there, and which ones can't.
    fn devices(&self, now: &OtherApps, cx: &mut Context<Self>) -> Div {
        let all = self.house.read(cx).devices().unwrap_or_default();
        let is_there = |device: &Device| now.devices.contains(&device.id);
        // Whoever looks for a plug that controls a lamp finds the lamp.
        let is_meant = |device: &&Device| is_there(device) || !device.minor && !device.hidden && device.part_of.is_none();
        let (fit, others): (Vec<_>, Vec<_>) = all.iter().filter(is_meant).partition(|device| device.fits_other_apps());
        let (usual, others_get_in): (Vec<_>, Vec<_>) =
            fit.into_iter().partition(|device| !device.lets_people_in() && device.careful.is_empty());
        let mut lines = |some: Vec<&Device>| -> Vec<FormOption> {
            some.into_iter().map(|device| self.device(device, is_there(device), cx)).collect()
        };
        let (usual, others_get_in) = (lines(usual), lines(others_get_in));
        let missing = (!others.is_empty()).then(|| {
            let mut names: Vec<_> = others.iter().take(NAMED).map(|device| device.name.as_str()).collect();
            let rest = others.len().saturating_sub(NAMED);
            let rest = (rest > 0).then(|| format!("{rest} more"));
            names.extend(rest.as_deref());
            format!("Other apps don't support these yet: {}", names.join(", "))
        });
        let style = cx.style();
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .when(!usual.is_empty(), |this| this.child(FormGroup::new().title("Devices in other apps").children(usual)))
            .when(!others_get_in.is_empty(), |this| {
                let note = "Anyone who can use the app at your home can open these too.";
                this.child(FormGroup::new().title("Locks and doors").note(note).children(others_get_in))
            })
            .children(missing.map(|words| {
                div().text_caption(&style).text_color(style.colors.text_secondary).child(words)
            }))
    }

    fn all(&self, now: &OtherApps, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let change = cx.listener(|this, is_on: &bool, _, cx| {
            this.change(ChangeOtherApps { is_on: Some(*is_on), ..ChangeOtherApps::default() }, cx);
        });
        let turn = on_off("is-on", "Use in other apps", now.is_on, cx, move |is_on, window, cx| change(&is_on, window, cx))
            .into_any_element();
        let about = "Use the devices in your hub from Apple Home, Google Home, Alexa, SmartThings and other apps that \
                     support Matter. They connect to the hub directly in your home's network.";
        let apps: Vec<_> = now.apps.iter().map(|app| self.app(app, cx)).collect();
        let add = Button::new("add-app", "Add an app").icon(Icon::Add).busy(self.asks);
        let add = add.on_click(cx.listener(|this, _, _, cx| this.ask_for_code(cx)));
        let title = if now.is_on { "Not every app works" } else { "Something went wrong" };
        let problem = now.problem.clone().map(|words| Notice::new(Tone::Caution, title).text(words));
        let connected = now.is_on.then(|| {
            FormGroup::new().title("Connected apps").children(apps).child(form_block().child(div().flex().child(add)))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(about))
            .child(FormGroup::new().child(form_row("Use in other apps", turn, cx)))
            .children(problem)
            .children(connected)
            .when(now.is_on, |this| this.child(self.devices(now, cx)))
            .into_any_element()
    }

    /// The code, or that an app was added with it.
    fn code(&self, code: &Code, now: &OtherApps, cx: &App) -> AnyElement {
        let style = cx.style();
        let words = |words: &'static str| div().text_body(&style).text_color(style.colors.text_secondary).child(words);
        if let Some(app) = now.apps.iter().find(|app| !code.known.contains(&app.number)) {
            let words = "It may take a moment until all devices are there.";
            return it_worked(format!("{} was added", name_of(app)), words, cx).into_any_element();
        }
        if code.invitation.until < Timestamp::now() {
            let notice = Notice::new(Tone::Caution, "This code has expired").text("Get a new one to add an app.");
            return notice.into_any_element();
        }
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(words(
                "In the other app, add a Matter device and scan this QR code or enter the setup code. The app needs a hub \
                 of its own at your home, such as a HomePod, a Nest Hub or an Echo.",
            ))
            .child(code_for_another_app(&code.invitation, cx))
            .child(words(
                "If the app warns you that the device isn't certified, add it anyway. Your hub is open source and has no \
                 paid certificate.",
            ))
            .into_any_element()
    }
}

impl Render for Others {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, "Couldn't change that").text(words));
        let content = match (&self.now, &self.code) {
            (Loaded::Loading, _) => div()
                .flex()
                .items_center()
                .justify_center()
                .h(px(160.))
                .child(progress_ring("asks", px(28.), cx))
                .into_any_element(),
            (Loaded::Failed(words), _) => could_not_load("Couldn't load other apps", words.clone()),
            (Loaded::Ready(now), Some(code)) => self.code(code, now, cx),
            (Loaded::Ready(now), None) => {
                let now = now.clone();
                self.all(&now, cx)
            }
        };
        let back = self.code.is_some().then(|| {
            Button::new("back", "Back").on_click(cx.listener(|this, _, _, cx| this.close_code(cx)))
        });
        let done = Button::new("done", "Done").primary().on_click(cx.listener(|this, _, window, cx| {
            this.close_code(cx);
            close_dialog(window, cx);
        }));
        let content = div().flex().flex_col().gap(px(14.)).children(trouble).child(content);
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(dialog_content(content, window, cx))
            .child(dialog_buttons(done, div().children(back), None, cx))
    }
}
