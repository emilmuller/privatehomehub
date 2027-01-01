//! Moving here from Home Assistant, with a backup of it: how to get one, what is in it, and what happens to each thing.
//!
//! The hub does the work. It goes on when somebody closes the window, and whoever opens it again sees how far it is.

use std::{
    path::PathBuf,
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, Entity, SharedString, Window, div, px, relative};
use hub_app::{Account, AskHub, CONNECTIONS, Loaded, Offer, ask_file, failure, go_to, keep, on_change, online_aside};
use hub_client::{
    Error, Progress, Session,
    protocol::house::{APPLIANCES, FinishImport, InBackup, OLD_AUTOMATIONS, OldKind, WaitingAutomation},
};
use hub_ui::{
    ActiveStyle, Button, Card, Cheer, FormGroup, FormOption, Icon, Kind, Notice, Smooth, StyledText, Tone, cheer,
    close_dialog, dialog_buttons, dialog_content, open_one_beside, progress_ring, row, row_icon, section_with, smooth,
    steps,
};
use hub_views::house::importing::{
    self as told, Found, FoundKind, about_all_waiting, after_import, ask_to_set_up, before_import, import_button,
    in_backup,
};
use uuid::Uuid;

use crate::{automations::AUTOMATION, heating, page::show_automations, signs, state::House};

const WIDTH: f32 = 480.;

const HOW: [&str; 3] = [
    "In Home Assistant, open Settings > System > Backups and create a backup with everything in it.",
    "Click the backup and download it.",
    "Choose the downloaded file here. You see what's in it before anything is imported.",
];

/// Whether whoever is signed in may move a home here.
pub fn may_import(cx: &App) -> bool {
    cx.global::<Account>().me.role.is_in_charge()
}

/// Opens the window for it, or the one that is open already.
pub fn open(window: &mut Window, cx: &mut App) {
    let make = |_: &mut Window, cx: &mut App| cx.new(Form::new);
    open_one_beside("import-home-assistant", "Import from Home Assistant", px(WIDTH), make, window, cx);
}

/// How far the upload is, and what the hub calls it. The part of the app that uploads writes it.
type Sent = Arc<Mutex<Option<(Uuid, Progress)>>>;

/// The one import that was begun on this computer.
struct Import {
    now: Now,
    trouble: Option<SharedString>,
    /// Counts up, so that the answer to something that was cancelled is nobody's.
    turn: usize,
}

enum Now {
    Nothing,
    Uploads(SharedString, Sent),
    /// The hub looks into it.
    Reads(Uuid),
    /// With the keys of the lamps and appliances that are selected.
    Ready(Uuid, InBackup, Vec<String>),
    Imports,
    Done(InBackup),
}

impl Import {
    fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |_| Self { now: Now::Nothing, trouble: None, turn: 0 })
    }

    /// Runs the next step. Its answer only counts if nobody has cancelled meanwhile.
    fn step<T: Send + 'static>(
        &mut self,
        now: Now,
        call: impl Future<Output = Result<T, Error>> + Send + 'static,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.turn += 1;
        (self.now, self.trouble) = (now, None);
        cx.notify();
        let (turn, answer) = (self.turn, online_aside(cx, call));
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            _ = this.update(cx, |this, cx| {
                if this.turn != turn {
                    return;
                }
                match answer {
                    Ok(answer) => then(this, answer, cx),
                    Err(error) => {
                        let words = failure(&error, cx);
                        this.cancel(cx);
                        this.trouble = Some(words);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn upload(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let (session, sent) = (Account::session(cx), Sent::default());
        let says = sent.clone();
        let upload = async move {
            let says = |id, progress| *says.lock().unwrap_or_else(PoisonError::into_inner) = Some((id, progress));
            session.upload_backup(&path, says).await
        };
        self.step(Now::Uploads(name.into(), sent), upload, Self::look, cx);
        let turn = self.turn;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                let goes_on = this.update(cx, |this, cx| {
                    cx.notify();
                    this.turn == turn
                });
                if !goes_on.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    fn look(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let look = async move { session.look_into_backup(id).await };
        self.step(
            Now::Reads(id),
            look,
            move |this, found, _| {
                let chosen = told::sure_ones(&found);
                this.now = Now::Ready(id, found, chosen);
            },
            cx,
        );
    }

    fn import(&mut self, cx: &mut Context<Self>) {
        let Now::Ready(id, _, chosen) = &self.now else { return };
        let (session, id, chosen) = (Account::session(cx), *id, FinishImport { appliances: Some(chosen.clone()) });
        let import = async move { session.finish_import(id, &chosen).await };
        self.step(Now::Imports, import, move |this, found, _| this.now = Now::Done(found), cx);
    }

    fn select(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Now::Ready(_, found, chosen) = &mut self.now {
            told::select(found, chosen, key);
            cx.notify();
        }
    }

    /// Begins anew. The hub deletes the backup.
    fn cancel(&mut self, cx: &mut Context<Self>) {
        self.turn += 1;
        let id = match &self.now {
            Now::Uploads(_, sent) => sent.lock().unwrap_or_else(PoisonError::into_inner).map(|(id, _)| id),
            Now::Reads(id) | Now::Ready(id, ..) => Some(*id),
            Now::Nothing | Now::Imports | Now::Done(_) => None,
        };
        (self.now, self.trouble) = (Now::Nothing, None);
        if let Some(id) = id {
            let session = Account::session(cx);
            online_aside(cx, async move {
                if let Err(error) = session.cancel_import(id).await {
                    tracing::debug!(%error, "the hub deletes the backup later");
                }
            })
            .detach();
        }
        cx.notify();
    }
}

struct Form {
    import: Entity<Import>,
}

impl Form {
    fn new(cx: &mut Context<Self>) -> Self {
        let import = Import::of(cx);
        cx.observe(&import, |_, _, cx| cx.notify()).detach();
        // What was imported the last time is over once its window is closed.
        import.update(cx, |import, cx| {
            if matches!(import.now, Now::Done(_)) {
                import.cancel(cx);
            }
        });
        Self { import }
    }

    fn choose(window: &mut Window, cx: &mut Context<Self>) {
        let asked = ask_file("Choose a backup of Home Assistant", Some(Offer("Backups", &["tar"])), window);
        cx.spawn(async move |this, cx| {
            let Some(path) = asked.await else { return };
            _ = this.update(cx, |this, cx| this.import.update(cx, |import, cx| import.upload(path, cx)));
        })
        .detach();
    }

    fn cancel(&self, name: &'static str, cx: &mut Context<Self>) -> Button {
        let cancel = cx.listener(|this: &mut Self, _, _, cx| this.import.update(cx, |import, cx| import.cancel(cx)));
        Button::new("again", name).on_click(cancel)
    }

    fn begin(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let trouble = self.import.read(cx).trouble.clone();
        let about = "Your devices, their network and their history move to your hub, so you don't have to add any device \
                     again. The assistant can set up your automations.";
        let safe = "A backup has passwords in it. Your hub deletes it after the import.";
        let content = div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(about))
            .child(steps(&HOW, cx))
            .child(div().text_caption(&style).child(safe));
        let trouble = trouble.map(|words| Notice::new(Tone::Critical, "Couldn't import the backup").text(words));
        page(content, window, cx).child(told_below(trouble)).child(dialog_buttons(
            Button::new("choose", "Choose backup").primary().on_click(cx.listener(|_, _, window, cx| {
                Self::choose(window, cx);
            })),
            Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx)),
            None,
            cx,
        ))
    }

    /// While something goes on that people wait for. None as the share is for what nobody can say.
    fn going(
        &self,
        title: &'static str,
        words: SharedString,
        share: Option<f32>,
        can_cancel: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let style = cx.style();
        let c = &style.colors;
        let heading = div().flex().items_center().gap(px(14.)).child(progress_ring("goes", px(22.), cx)).child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().text_subtitle(&style).child(title))
                .child(div().text_caption(&style).truncate().child(words)),
        );
        let bar = share.map(|share| {
            let done = div().h_full().rounded_full().bg(c.accent).w(relative(share.clamp(0.01, 1.)));
            div().h(px(6.)).rounded_full().bg(c.control_border).child(done)
        });
        let content = div().flex().flex_col().gap(px(16.)).child(heading).children(bar);
        page(content, window, cx).child(dialog_buttons(
            Button::new("hide", "Hide").on_click(|_, window, cx| close_dialog(window, cx)),
            div().when(can_cancel, |this| this.child(self.cancel("Cancel", cx))),
            None,
            cx,
        ))
    }

    /// The lamps and everything else that isn't smart itself, for people to select.
    fn appliances(&self, found: &InBackup, chosen: &[String], cx: &mut Context<Self>) -> Option<FormGroup> {
        let options = found.appliances.iter().enumerate().map(|(index, one)| {
            let key = one.key.clone();
            FormOption::new(("appliance", index), one.name.clone())
                .text(told::controlled_by(one))
                .picture(signs::named(told::icon_of(one)).size(px(20.)).flex_none())
                .ticked(chosen.contains(&one.key))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.import.update(cx, |import, cx| import.select(&key, cx));
                }))
        });
        let options: Vec<_> = options.collect();
        let group = FormGroup::new().title("Lamps and appliances").note(told::about_appliances(found));
        (!options.is_empty()).then(|| group.children(options))
    }

    fn found(&self, found: &InBackup, chosen: &[String], window: &mut Window, cx: &mut Context<Self>) -> Div {
        let lines = in_backup(found);
        let rows = lines.iter().enumerate().map(|(index, one)| found_row(one, index == 0, cx));
        let problem = found.problem.clone().map(|words| Notice::new(Tone::Caution, words));
        let before = before_import(found)
            .map(|words| Notice::new(Tone::Caution, "Turn off Home Assistant before you import").text(words));
        let content = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .children(problem)
            .when(!lines.is_empty(), |this| this.child(Card::new().flush().children(rows.collect::<Vec<_>>())))
            .children(self.appliances(found, chosen, cx))
            .children(before);
        let import = cx.listener(|this: &mut Self, _, _, cx| this.import.update(cx, |import, cx| import.import(cx)));
        let other = self.cancel("Choose another backup", cx);
        let main = match import_button(found) {
            Some(name) => Button::new("import", name).primary().on_click(import),
            None => Button::new("close", "Close").on_click(|_, window, cx| close_dialog(window, cx)),
        };
        page(content, window, cx).child(dialog_buttons(main, other, None, cx))
    }

    fn done(&self, found: &InBackup, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let sign = div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(44.))
            .rounded_full()
            .bg(style.colors.added.opacity(0.16))
            .child(Icon::Check.size(px(22.)).text_color(style.colors.added))
            .children(cheer(Cheer::Sparks(style.colors.added), 1, px(44.)));
        let words = div()
            .flex_1()
            .min_w_0()
            .child(div().text_subtitle(&style).child("Import complete"))
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(after_import(found)));
        let all = told::imported_appliances(found).into_iter().chain(in_backup(found));
        let next = all.filter_map(|one| match one.kind {
            FoundKind::Connected | FoundKind::Appliances => Some((one, None)),
            FoundKind::Failed => Some((one, Some("Sign in"))),
            FoundKind::Plugin => Some((Found { about: String::new(), ..one }, Some("Add plugin"))),
            _ => None,
        });
        let next = next.enumerate().map(|(index, (one, button))| {
            let button = button.map(|name| {
                let open = Button::new(("plugin", index), name).on_click(|_, window, cx| {
                    close_dialog(window, cx);
                    go_to(CONNECTIONS, cx);
                });
                open.into_any_element()
            });
            let buttons = button.into_iter().collect();
            row(row_icon(icon(one.kind), cx), one.title, one.about, buttons, index == 0, cx)
        });
        let next: Vec<_> = next.collect();
        let content = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(div().flex().items_center().gap(px(14.)).child(sign).child(words))
            .when(!next.is_empty(), |this| this.child(Card::new().flush().children(next)));
        let done = Button::new("done", "Done").on_click(|_, window, cx| close_dialog(window, cx));
        let (main, other) = match found.automations.is_empty() {
            true => (done.primary(), None),
            false => {
                let show = Button::new("automations", "Set up automations").primary().on_click(|_, window, cx| {
                    close_dialog(window, cx);
                    show_automations(cx);
                });
                (show, Some(done))
            }
        };
        page(content, window, cx).child(dialog_buttons(main, div().children(other), None, cx))
    }
}

fn icon(kind: FoundKind) -> Icon {
    match kind {
        FoundKind::Devices => Icon::Devices,
        FoundKind::Network => Icon::Named("router"),
        FoundKind::History => Icon::History,
        FoundKind::Automations => Icon::Named(AUTOMATION),
        FoundKind::Appliances => Icon::Named("idea"),
        FoundKind::Plugin | FoundKind::Connected => Icon::Named("plug"),
        FoundKind::Failed => Icon::Warning,
        FoundKind::Unknown => Icon::Info,
    }
}

fn found_row(one: &Found, is_first: bool, cx: &App) -> Div {
    row(row_icon(icon(one.kind), cx), one.title.clone(), one.about.clone(), Vec::new(), is_first, cx)
}

/// What is above the buttons of the window.
fn page(content: impl IntoElement, window: &Window, cx: &App) -> Div {
    div().flex().flex_col().gap(px(12.)).child(dialog_content(content, window, cx))
}

fn told_below(notice: Option<Notice>) -> Smooth {
    smooth("told").in_gap(px(12.)).children(notice)
}

impl Render for Form {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        /// What the page is about, without holding on to the import.
        enum Page {
            Begin,
            Goes(&'static str, SharedString, Option<f32>, bool),
            Found(InBackup, Vec<String>),
            Done(InBackup),
        }
        let shown = match &self.import.read(cx).now {
            Now::Nothing => Page::Begin,
            Now::Uploads(name, sent) => {
                let sent = *sent.lock().unwrap_or_else(PoisonError::into_inner);
                let share = sent.map_or(0., |(_, now)| now.sent as f32 / now.total.max(1) as f32);
                Page::Goes("Uploading the backup to your hub", name.clone(), Some(share), true)
            }
            Now::Reads(_) => Page::Goes("Reading the backup", "This can take a minute".into(), None, true),
            Now::Ready(_, found, chosen) => Page::Found(found.clone(), chosen.clone()),
            Now::Imports => Page::Goes("Importing", "This can take a minute".into(), None, false),
            Now::Done(found) => Page::Done(found.clone()),
        };
        match shown {
            Page::Begin => self.begin(window, cx),
            Page::Goes(title, words, share, can_cancel) => self.going(title, words, share, can_cancel, window, cx),
            Page::Found(found, chosen) => self.found(&found, &chosen, window, cx),
            Page::Done(found) => self.done(&found, window, cx),
        }
    }
}

/// What Home Assistant did automatically and nobody has set up here yet.
pub struct Waiting {
    all: Loaded<Vec<WaitingAutomation>>,
    /// The devices that are here and answer. What the hub can do with one of these depends on them.
    there: Vec<(Uuid, SharedString)>,
    fetch: Rc<dyn Fn(&mut Context<Self>)>,
}

impl Waiting {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            let call = |session: Session| async move { session.waiting_automations().await };
            let fetch: Rc<dyn Fn(&mut Context<Self>)> = Rc::new(Loaded::fetcher(|this: &mut Self| &mut this.all, call));
            fetch(cx);
            on_change(cx, &[OLD_AUTOMATIONS, APPLIANCES], |this, cx| this.fetch.clone()(cx));
            let house = House::of(cx);
            cx.observe(&house, |this, house, cx| {
                let devices = house.read(cx).devices().unwrap_or_default();
                let answers = devices.into_iter().filter(|device| device.reachable);
                let there = answers.map(|device| (device.id, device.name.into())).collect();
                if this.there != there {
                    this.there = there;
                    if this.all.ready().is_some_and(|all| !all.is_empty()) {
                        this.fetch.clone()(cx);
                    }
                }
            })
            .detach();
            Self { all: Loaded::Loading, there: Vec::new(), fetch }
        })
    }

    fn dismiss(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if let Some(all) = self.all.ready_mut() {
            all.retain(|one| one.id != id);
        }
        cx.notify();
        let session = Account::session(cx);
        cx.ask(async move { session.dismiss_waiting_automation(id).await }, |_, answer, cx| {
            if let Err(error) = answer {
                hub_app::say_here(failure(&error, cx), cx);
            }
        })
        .detach();
    }

    /// Has the hub set up those of them that it has understood, one after the other, and then the assistant the others.
    fn set_up(&mut self, which: Vec<Uuid>, rest: Option<String>, cx: &mut Context<Self>) {
        if let Some(all) = self.all.ready_mut() {
            all.retain(|one| !which.contains(&one.id));
        }
        cx.notify();
        let session = Account::session(cx);
        let work = async move {
            for id in which {
                session.set_up_waiting_automation(id).await?;
            }
            Ok(())
        };
        cx.ask(work, |this: &mut Self, answer: Result<(), Error>, cx| {
            if let Err(error) = answer {
                hub_app::say_here(failure(&error, cx), cx);
                // What isn't set up is still waiting.
                this.fetch.clone()(cx);
            }
        })
        .detach();
        if let Some(rest) = rest {
            hub_chat_ui::ask(rest, cx);
        }
    }

    /// Below the automations of the hub. Nothing if there is none.
    pub fn list(cx: &mut App) -> Option<Div> {
        let this = Self::of(cx);
        let all = this.read(cx).all.ready().filter(|all| !all.is_empty())?.clone();
        // The heating of a room has a window of its own, where somebody checks it.
        let (known, rest): (Vec<_>, Vec<_>) =
            all.iter().filter(|one| one.kind != OldKind::Thermostat).partition(|one| one.does.is_some());
        let set_up_all = (known.len() + rest.len() > 1).then(|| {
            let known: Vec<Uuid> = known.iter().map(|one| one.id).collect();
            let rest = (!rest.is_empty()).then(|| "Set up all the automations from Home Assistant.".to_owned());
            let icon = if rest.is_some() { Icon::Assistant } else { Icon::Named(AUTOMATION) };
            let this = this.clone();
            Button::new("set-up-all", "Set up all").icon(icon).on_click(move |_, _, cx| {
                this.update(cx, |this, cx| this.set_up(known.clone(), rest.clone(), cx));
            })
        });
        let rows = all.iter().enumerate().map(|(index, one)| {
            let (id, ask, waiting) = (one.id, ask_to_set_up(one), this.clone());
            let set_up = Button::new(("set-up", index), "Set up");
            // For a thermostat there is a window, and nobody has to write anything.
            let is_open = one.kind == OldKind::Thermostat && !one.waits_for.is_empty();
            let set_up = set_up.needs(is_open.then(|| told::turn_on_first(one)));
            let heats = one.heating.clone().and_then(|setup| Some((heating::room_for(&setup, cx)?, setup)));
            let by_hub = one.does.is_some().then(|| this.clone());
            let set_up = match heats {
                _ if let Some(this) = by_hub => set_up
                    .icon(Icon::Named(AUTOMATION))
                    .on_click(move |_, _, cx| this.update(cx, |this, cx| this.set_up(vec![id], None, cx))),
                Some((room, setup)) => set_up.icon(Icon::Named("thermostat")).on_click(move |_, window, cx| {
                    heating::open(room, Some(setup.clone()), window, cx);
                }),
                None => set_up.icon(Icon::Assistant).on_click(move |_, _, cx| hub_chat_ui::ask(ask.clone(), cx)),
            };
            let dismiss = Button::new(("dismiss", index), "Dismiss")
                .kind(Kind::Subtle)
                .on_click(move |_, _, cx| waiting.update(cx, |this, cx| this.dismiss(id, cx)));
            let actions = vec![dismiss.into_any_element(), set_up.into_any_element()];
            let icon = if one.kind == OldKind::Thermostat { "thermostat" } else { AUTOMATION };
            row(row_icon(Icon::Named(icon), cx), one.name.clone(), told::about_waiting(one), actions, index == 0, cx)
        });
        let rows: Vec<_> = rows.collect();
        let words = about_all_waiting(&all);
        Some(section_with("From Home Assistant", words, set_up_all, cx).child(Card::new().flush().children(rows)))
    }
}
