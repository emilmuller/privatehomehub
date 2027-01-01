//! Where copies of everything are kept, for whoever takes care of the hub.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, ClickEvent, Context, Entity, Pixels, SharedString, WeakEntity, Window, div, linear_color_stop,
    linear_gradient, px,
};
use gpui_kit::{App, Focusable};
use hub_app::{Account, AskHub, Loaded, Part, Section, Seen, failure, on_change, online, words};
use hub_client::{
    Error, Session,
    protocol::{Backup, BackupOverview, Disk, Folder, MoveFiles, NewBackup, Offer, PlaceConfig, Role},
};
use hub_ui::{
    ActiveStyle, Button, Card, DetailRows, Details, Field, FormGroup, FormOption, Icon, Kind, Notice, Segmented,
    StyledText, Sure, Tone, close_dialog, close_dialog_then, dialog_buttons, dialog_content, form_block, heading,
    in_order, motion::Appears, open_dialog, page, page_width, paper, progress_ring, region, row, row_icon, smooth,
};
use hub_views::backups::{
    self, Sign, Station, Verdict,
    services::{SERVICES, Service},
};
use jiff::ZonedDateTime;

use crate::{recovery_key, restore_points::RestorePoints};

pub const BACKUPS: Section = Section::new("backups", "Storage and backup", Icon::Server, |window, cx| {
    cx.new(|cx| BackupsPage::new(window, cx)).into()
})
.seen(Seen::App)
.parts(&[
    Part::of("Restore points", Icon::History).also("go back in time, snapshot, undo everything"),
    Part::of("Recovery key", Icon::Key),
    Part::of("Backups", Icon::Server).also("back up, is everything safe, safe copy, copy in the cloud, sikkerhetskopi"),
])
.setting()
.also("disk space, storage full, hard drive, usb, nas, lagring")
.for_administrators();

/// With less room than this the places are below each other.
const THREE_BESIDE_EACH_OTHER: Pixels = px(620.);

struct BackupsPage {
    overview: Loaded<BackupOverview>,
    offers: Loaded<Vec<Offer>>,
    trouble: Option<SharedString>,
    restore_points: Entity<RestorePoints>,
}

impl BackupsPage {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Loaded::follow(
            cx,
            &["backups"],
            |this: &mut Self| &mut this.overview,
            |session| async move { session.backups().await },
        );
        Loaded::follow(
            cx,
            &[],
            |this: &mut Self| &mut this.offers,
            |session| async move { session.backup_offers(None).await },
        );
        // What it says about files is only about how many there are.
        on_change(cx, &["files"], |this, cx| {
            if this.overview.ready().is_some_and(|overview| overview.backups.is_empty()) {
                let session = Account::session(cx);
                Loaded::fetch(cx, |this: &mut Self| &mut this.overview, async move { session.backups().await });
            }
        });
        Self {
            overview: Loaded::Loading,
            offers: Loaded::Loading,
            trouble: None,
            restore_points: cx.new(|cx| RestorePoints::new(window, cx)),
        }
    }

    fn call<T, F>(
        &mut self,
        cx: &mut Context<Self>,
        call: impl FnOnce(Session) -> F,
        then: impl FnOnce(&mut Self, T) + 'static,
    ) where
        T: Send + 'static,
        F: Future<Output = Result<T, Error>> + Send + 'static,
    {
        cx.ask(call(Account::session(cx)), |this, answer, cx| {
            this.trouble = None;
            match answer {
                Ok(answer) => then(this, answer),
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
    }

    fn choose_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        open_dialog(
            "Back up to another disk",
            px(540.),
            move |window, cx| cx.new(|cx| DiskForm::new(Purpose::Copy, window, cx)),
            window,
            cx,
        );
    }

    fn choose_service(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.overview.ready().map_or(0, |overview| overview.bytes);
        open_dialog(
            "Back up to the cloud",
            px(600.),
            move |_, cx| cx.new(|cx| ServiceForm::new(Purpose::Copy, now, cx)),
            window,
            cx,
        );
    }

    fn choose_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(overview) = self.overview.ready() else { return };
        let (own, now) = (overview.home.own, overview.bytes);
        let form = HomeForm { own, now, busy: false, trouble: None };
        open_dialog("Move your files", px(540.), |_, cx| cx.new(|_| form), window, cx);
    }

    /// One of the places. In a narrow window it is a line, with a line for each of the others below it.
    fn station(
        &self,
        icon: Icon,
        place: Station,
        action: Option<Button>,
        is_line: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let radius = style.metrics.card_radius;
        let window = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(52.))
            .rounded(px(16.))
            .border_1()
            // Like the windows of the house: there is light where somebody is home.
            .map(|this| match place.is_lit {
                true => this
                    .bg(c.accent_ground)
                    .border_color(c.selected_border)
                    .shadow(vec![gpui_kit::BoxShadow {
                        color: c.accent.opacity(0.45),
                        blur_radius: px(26.),
                        offset: gpui_kit::point(px(0.), px(0.)),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .child(icon.size(px(24.)).text_color(c.on_accent)),
                false => this
                    .bg(c.control)
                    .border_color(c.control_border)
                    .child(icon.size(px(24.)).text_color(c.text_tertiary)),
            });
        let progress = place.progress.map(|share| {
            let bar = div().h_full().rounded_full().bg(c.accent).w(gpui_kit::relative(share.clamp(0.02, 1.)));
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .pt(px(12.))
                .child(div().flex_1().h(px(6.)).rounded_full().bg(c.control_border).child(bar))
                .child(div().text_caption(&style).child(format!("{:.0} %", (share * 100.).floor())))
        });
        let words = div()
            .child(div().text_strong(&style).child(place.title))
            .child(div().text_note(&style).child(place.text))
            .children(progress);
        let action = action.map(|action| div().flex().flex_none().child(action));
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .rounded(radius)
            .child(paper(radius))
            .when(place.is_lit, |this| {
                this.child(div().absolute().inset_0().rounded(radius).bg(linear_gradient(
                    180.,
                    linear_color_stop(c.selected, 0.),
                    linear_color_stop(c.selected.opacity(0.), 0.7),
                )))
            })
            .child(match is_line {
                true => div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .p(px(16.))
                    .child(window)
                    .child(div().flex_1().min_w_0().child(words))
                    .children(action),
                false => div()
                    .relative()
                    .flex()
                    .flex_col()
                    .h_full()
                    .min_h(px(232.))
                    .p(px(20.))
                    .child(window)
                    .child(words.py(px(16.)))
                    .child(div().flex_1())
                    .children(action),
            })
            .into_any_element()
    }

    fn stations(&self, overview: &BackupOverview, room: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let place = &overview.home;
        let icon = match (place.own, place.on_a_disk) {
            (true, _) => Icon::Home,
            (false, true) => Icon::Disk,
            (false, false) => Icon::Cloud,
        };
        let action = match place.moving {
            Some(_) => Button::new("turn-around", "Cancel move").on_click(cx.listener(|this, _, _, cx| {
                this.call(cx, async move |session: Session| session.turn_files_around().await, |_, ()| {});
            })),
            None => Button::new("choose-home", "Move files")
                .on_click(cx.listener(|this, _, window, cx| this.choose_home(window, cx))),
        };
        let home = (icon, Station::home(overview), Some(action));
        let disk = Station::disk(overview);
        let choose_disk = disk.is_empty.then(|| {
            Button::new("choose-disk", "Choose disk")
                .primary()
                .on_click(cx.listener(|this, _, window, cx| this.choose_disk(window, cx)))
        });
        let cloud = Station::cloud(overview, self.offers.ready().map_or(&[], |offers| offers));
        let choose_service = cloud.is_empty.then(|| {
            Button::new("choose-service", "Compare prices")
                .on_click(cx.listener(|this, _, window, cx| this.choose_service(window, cx)))
        });
        let stations = [home, (Icon::Disk, disk, choose_disk), (Icon::Cloud, cloud, choose_service)];
        let is_line = room < THREE_BESIDE_EACH_OTHER;
        let stations = stations.into_iter().enumerate().map(|(turn, (icon, station, action))| {
            let station = self.station(icon, station, action, is_line, cx);
            let place = div().flex().min_w_0().when(!is_line, |this| this.flex_1()).child(station);
            place.appears(("station", turn))
        });
        let stations: Vec<_> = stations.collect();
        let places = div().flex().gap(if is_line { px(12.) } else { px(16.) });
        places.when(is_line, |this| this.flex_col()).children(stations).into_any_element()
    }

    fn backup(&self, backup: &Backup, first: bool, running: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let id = backup.id;
        let text = backups::state(backup, &ZonedDateTime::now(), region());
        let front = match (backups::needs_attention(backup), running) {
            (true, _) => row_icon(Icon::Warning, cx).text_color(c.critical).into_any_element(),
            (_, true) => {
                let ring = progress_ring(("copying", id.as_u128() as usize), px(20.), cx);
                div().flex_none().w(px(24.)).flex().justify_center().child(ring).into_any_element()
            }
            _ => row_icon(Icon::Success, cx).into_any_element(),
        };
        let title = format!("Stop backing up to {}?", backup.name);
        let more = Button::icon_only(("remove", id.as_u128() as usize), Icon::Delete, "Remove backup")
            .kind(Kind::Subtle)
            .on_click(cx.listener(move |_, _, window, cx| {
                let words = "Existing backup files aren't deleted, and the recovery key still opens them.";
                let then = move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                    this.call(cx, async move |session| session.remove_backup(id).await, |_, ()| {});
                };
                Sure::lose(title.clone(), words, "Stop backup", Sure::then(then, window, cx), window, cx);
            }));
        row(front, format!("{}, {}", backup.name, backup.place), text, vec![more.into_any_element()], first, cx)
            .into_any_element()
    }

    fn places(&self, overview: &BackupOverview, cx: &mut Context<Self>) -> Option<AnyElement> {
        if overview.backups.is_empty() {
            return None;
        }
        let running = overview.running;
        let head = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(heading("Backups", "", cx).flex_1())
            .child(
                Button::new("another-disk", "Add disk")
                    .icon(Icon::Disk)
                    .on_click(cx.listener(|this, _, window, cx| this.choose_disk(window, cx))),
            )
            .child(
                Button::new("another-service", "Add cloud service")
                    .icon(Icon::Cloud)
                    .on_click(cx.listener(|this, _, window, cx| this.choose_service(window, cx))),
            )
            .child(Button::new("run", "Back up now").icon(Icon::Refresh).busy(running).on_click(cx.listener(
                |this, _, _, cx| {
                    this.call(cx, async move |session: Session| session.run_backups().await, |_, ()| {});
                },
            )));
        let rows = overview.backups.iter().enumerate();
        let rows: Vec<_> = rows.map(|(n, it)| (it.id, self.backup(it, n == 0, running, cx))).collect();
        let rows = in_order("backups", px(0.), rows);
        let about = backups::about_backups(overview, &ZonedDateTime::now(), region()).into_iter();
        let details = about.fold(DetailRows::new(), |rows, (name, words)| rows.lines(name, words));
        let card = Card::new().flush().child(rows).child(Details::new("details", details));
        Some(div().flex().flex_col().gap(px(10.)).pt(px(12.)).child(head).child(card).into_any_element())
    }

    /// What happens to every file, wherever it is.
    fn storage(overview: &BackupOverview) -> impl IntoElement + use<> {
        let about = backups::about_storage(overview).into_iter();
        let details = about.fold(DetailRows::new(), |rows, (name, words)| rows.lines(name, [words]));
        Card::new().flush().child(Details::new("storage", details).alone("File storage"))
    }

    fn recovery_key(&self, overview: &BackupOverview, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let is_owner = is_owner(cx);
        let copy = overview.key_copy.as_ref();
        // Without a backup, there is nothing it could open.
        let is_needed = !overview.backups.is_empty() && copy.is_some_and(|copy| !copy.is_complete());
        let saved = copy.and_then(|copy| copy.saved_at).map(words::date);
        let words = backups::recovery::about(overview, is_owner, saved.as_deref());
        let button = is_owner.then(|| {
            let show = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                recovery_key::show(is_needed, window, cx);
            };
            match is_needed {
                true => Button::new("save-key", "Save key").primary().on_click(show),
                false => Button::new("show-key", "Show key").icon(Icon::Eye).on_click(show),
            }
        });
        let actions = button.into_iter().map(|button| button.into_any_element()).collect();
        Card::new().flush().child(row(row_icon(Icon::Key, cx), "Recovery key", words, actions, true, cx))
    }
}

fn is_owner(cx: &App) -> bool {
    cx.global::<Account>().me.role == Role::Owner
}

impl Render for BackupsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let purpose = "Where your files and backups are stored. Everything is encrypted.";
        let Some(overview) = self.overview.ready().cloned() else {
            return page("backups", BACKUPS.name, purpose, self.overview.show(cx, |_| div().into_any_element()), cx);
        };
        let Verdict { sign, is_good, title, text } = Verdict::of(&overview, is_owner(cx));
        let icon = match sign {
            Sign::Trouble => Icon::Warning,
            Sign::Restoring => Icon::Download,
            Sign::Copying => Icon::Upload,
            Sign::Shield => Icon::Shield,
            Sign::Key => Icon::Key,
        };
        let color = if is_good { style.colors.text_secondary } else { style.colors.waiting_text };
        let verdict = div()
            .flex()
            .items_center()
            .gap(px(18.))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(42.))
                    .rounded_full()
                    .bg(color.opacity(0.16))
                    .child(icon.size(px(20.)).text_color(color)),
            )
            .child(
                div().min_w_0().child(div().text_title(&style).child(title)).child(div().text_note(&style).child(text)),
            )
            .appears("verdict");
        let lost = overview.lost > 0;
        let frozen = overview.backups.iter().find(|it| it.frozen).filter(|_| lost).map(|backup| {
            let id = backup.id;
            Notice::new(Tone::Caution, format!("{} may still have these files", backup.name))
                .text("Restoring from this service usually costs a few cents and takes up to two days.")
                .child(div().flex().pt(px(8.)).child(Button::new("bring-back", "Restore files").on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.call(cx, async move |session: Session| session.bring_back_from(id).await, |_, ()| {});
                    },
                ))))
        });
        page(
            "backups",
            BACKUPS.name,
            purpose,
            div()
                .flex()
                .flex_col()
                .gap(px(20.))
                .child(smooth("trouble").in_gap(px(20.)).children(
                    self.trouble.clone().map(|words| Notice::new(Tone::Critical, "Something went wrong").text(words)),
                ))
                .child(verdict)
                .children(frozen)
                .child(self.stations(&overview, page_width(window, cx), cx))
                .children(self.places(&overview, cx))
                .child(self.recovery_key(&overview, cx))
                .child(self.restore_points.clone())
                .child(Self::storage(&overview)),
            cx,
        )
    }
}

/// What somebody is looking for a place for.
#[derive(Clone, Copy, PartialEq)]
enum Purpose {
    Copy,
    /// The files themselves.
    Home,
}

impl Purpose {
    /// Tries the new place, and closes the dialog when it works.
    fn use_place<V: 'static>(
        self,
        name: String,
        place: PlaceConfig,
        window: &mut Window,
        cx: &mut Context<V>,
        failed: impl FnOnce(&mut V, SharedString) + 'static,
    ) {
        let session = Account::session(cx);
        let done = online(cx, async move {
            match self {
                Self::Copy => {
                    session.add_backup(&NewBackup { name, place }).await?;
                    let copy = session.backups().await.ok().and_then(|overview| overview.key_copy);
                    Ok(if copy.is_none_or(|copy| copy.is_complete()) { Next::Close } else { Next::SaveKey })
                }
                Self::Home => session.move_files(&MoveFiles { name, place: Some(place) }).await.map(|()| Next::Close),
            }
        });
        finish(done, window, cx, failed);
    }
}

/// What follows once a place works.
enum Next {
    Close,
    /// The owner has no copy of the key that opens this backup.
    SaveKey,
}

fn finish<V: 'static>(
    done: impl Future<Output = Result<Next, Error>> + 'static,
    window: &mut Window,
    cx: &mut Context<V>,
    failed: impl FnOnce(&mut V, SharedString) + 'static,
) {
    cx.spawn_in(window, async move |this: WeakEntity<V>, cx| {
        let done = done.await;
        this.update_in(cx, |this, window, cx| match done {
            Ok(Next::SaveKey) if is_owner(cx) => {
                close_dialog_then(window, cx, |window, cx| recovery_key::show(true, window, cx));
            }
            Ok(_) => close_dialog(window, cx),
            Err(error) => {
                let words = failure(&error, cx);
                failed(this, words);
                cx.notify();
            }
        })
    })
    .detach();
}

/// The kinds of places the files themselves can move to.
struct HomeForm {
    /// They are in the hub's own folder.
    own: bool,
    /// How much there is, in bytes.
    now: u64,
    busy: bool,
    trouble: Option<SharedString>,
}

impl HomeForm {
    fn come_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.trouble = None;
        let session = Account::session(cx);
        let done = online(cx, async move {
            session.move_files(&MoveFiles { name: String::new(), place: None }).await.map(|()| Next::Close)
        });
        finish(done, window, cx, |this: &mut Self, words| {
            this.busy = false;
            this.trouble = Some(words);
        });
        cx.notify();
    }
}

impl Render for HomeForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = style.colors.clone();
        let choice = |n: usize, icon: Icon, title: &'static str, text: &'static str| {
            FormOption::new(("home", n), title).text(text).icon(icon, cx)
        };
        let now = self.now;
        let disk = choice(1, Icon::Disk, "Another disk", "A larger disk or a network drive").on_click(cx.listener(
            |_, _, window, cx| {
                close_dialog_then(window, cx, |window, cx| {
                    let make =
                        |window: &mut Window, cx: &mut App| cx.new(|cx| DiskForm::new(Purpose::Home, window, cx));
                    open_dialog("Move files to another disk", px(540.), make, window, cx);
                });
            },
        ));
        let service = choice(2, Icon::Cloud, "Cloud service", "Unlimited space for a monthly fee").on_click(
            cx.listener(move |_, _, window, cx| {
                close_dialog_then(window, cx, move |window, cx| {
                    let make =
                        move |_: &mut Window, cx: &mut App| cx.new(|cx| ServiceForm::new(Purpose::Home, now, cx));
                    open_dialog("Move files to a cloud service", px(600.), make, window, cx);
                });
            }),
        );
        let home = (!self.own).then(|| {
            choice(0, Icon::Home, "This hub", "The disk the hub is installed on")
                .on_click(cx.listener(|this, _, window, cx| this.come_home(window, cx)))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(div().text_body(&style).text_color(c.text_secondary).child(
                "This moves all photos, videos and files, including those in chats. You can keep using them during \
                 the move. They're always stored encrypted.",
            ))
            .child(FormGroup::new().children(home).child(disk).child(service))
            .children(self.busy.then(|| progress_ring("coming-home", px(20.), cx)))
            .child(smooth("trouble").in_gap(px(8.)).children(
                self.trouble.clone().map(|words| Notice::new(Tone::Critical, "Something went wrong").text(words)),
            ))
    }
}

/// Where on the hub's computer something can go.
#[derive(Clone, Copy, PartialEq)]
enum Spot {
    Disk(usize),
    /// What is written into the field.
    Folder,
}

struct DiskForm {
    purpose: Purpose,
    disks: Loaded<Vec<Disk>>,
    chosen: Option<Spot>,
    folder: Entity<InputState>,
    busy: bool,
    trouble: Option<SharedString>,
}

impl DiskForm {
    fn new(purpose: Purpose, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // One that is plugged in now is there a moment later.
        cx.spawn(async move |this, cx| {
            loop {
                let asked = this.update(cx, |_, cx| {
                    let session = Account::session(cx);
                    Loaded::fetch(cx, |this: &mut Self| &mut this.disks, async move { session.backup_disks().await });
                });
                if asked.is_err() {
                    return;
                }
                cx.background_executor().timer(std::time::Duration::from_secs(2)).await;
            }
        })
        .detach();
        let example = if cfg!(windows) { r"\\server\backup" } else { "/mnt/backup" };
        let folder = cx.new(|cx| InputState::new(window, cx).placeholder(example));
        cx.observe(&folder, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&folder, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.done(window, cx);
            }
        })
        .detach();
        Self { purpose, disks: Loaded::Loading, chosen: None, folder, busy: false, trouble: None }
    }

    fn place(&self, cx: &App) -> Option<(String, PlaceConfig)> {
        let (name, path) = match self.chosen? {
            Spot::Disk(index) => {
                let disk = self.disks.ready()?.get(index)?;
                let folder = if self.purpose == Purpose::Home { &disk.files } else { &disk.folder };
                (disk.name.clone(), folder.clone())
            }
            Spot::Folder => {
                let path = self.folder.read(cx).value().trim().to_owned();
                // The hub may run on another system, so both kinds of separators count.
                let name = path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(&path);
                (name.to_owned(), path.into())
            }
        };
        (!name.is_empty()).then_some((name, PlaceConfig::Folder(Folder { path })))
    }

    fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((name, place)) = self.place(cx).filter(|_| !self.busy) else { return };
        self.busy = true;
        self.trouble = None;
        self.purpose.use_place(name, place, window, cx, |this: &mut Self, words| {
            this.busy = false;
            this.trouble = Some(words);
        });
        cx.notify();
    }
}

impl DiskForm {
    /// Not everything is a disk of its own: a drive in the network, for example, or a folder another program copies.
    /// Its path is asked for once it is chosen.
    fn other_folder(&self, cx: &mut Context<Self>) -> (FormOption, Option<Field>) {
        let is_chosen = self.chosen == Some(Spot::Folder);
        let option = FormOption::new("other-folder", "Other folder")
            .text("Such as a network drive or a synced folder")
            .icon(Icon::Folder, cx)
            .chosen(is_chosen)
            .on_click(cx.listener(|this, _, window, cx| {
                if this.chosen != Some(Spot::Folder) {
                    this.chosen = Some(Spot::Folder);
                    window.focus(&this.folder.focus_handle(cx), cx);
                    cx.notify();
                }
            }));
        (option, is_chosen.then(|| Field::new(&self.folder, "Full path on the hub's computer")))
    }
}

impl Render for DiskForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = style.colors.clone();
        let (words, button) = match self.purpose {
            Purpose::Copy => (
                "The hub creates its own folder and doesn't change anything else on the disk. You can unplug the disk \
                 at any time. The backup continues when you reconnect it.",
                "Back up here",
            ),
            Purpose::Home => (
                "The hub creates its own folder and doesn't change anything else on the disk. Keep the disk \
                 connected, or your photos and files won't open.",
                "Move here",
            ),
        };
        let list = match self.disks.ready() {
            None => self.disks.show(cx, |_| div().into_any_element()),
            Some(disks) => {
                let is_home = self.purpose == Purpose::Home;
                let only_home = disks.iter().all(|disk| disk.holds_the_hub);
                // There, the files are already.
                let others = disks.iter().enumerate().filter(|(_, disk)| !is_home || !disk.holds_the_hub);
                let rows = others.map(|(index, disk)| {
                    let warning = disk.holds_the_hub.then(|| Icon::Warning.size(px(16.)).text_color(c.waiting_text));
                    FormOption::new(("disk", index), disk.name.clone())
                        .text(backups::about_disk(disk))
                        .icon(Icon::Disk, cx)
                        .chosen(self.chosen == Some(Spot::Disk(index)))
                        .children(warning)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.chosen = Some(Spot::Disk(index));
                            cx.notify();
                        }))
                });
                let rows: Vec<_> = rows.collect();
                let waiting = only_home.then(|| {
                    let words = "Connect a USB disk to the hub's computer to see it here.";
                    form_block()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(progress_ring("waiting", px(16.), cx))
                        .child(div().flex_1().min_w_0().text_body(&style).text_color(c.text_secondary).child(words))
                });
                let (other, path) = self.other_folder(cx);
                let choices = FormGroup::new().children(rows).children(waiting).child(other).children(path);
                choices.into_any_element()
            }
        };
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(div().text_body(&style).text_color(c.text_secondary).child(words))
            .child(list)
            .child(smooth("trouble").in_gap(px(8.)).children(
                self.trouble.clone().map(|words| Notice::new(Tone::Critical, "Can't use this location").text(words)),
            ))
            .child(dialog_buttons(
                Button::new("use-disk", button)
                    .primary()
                    .busy(self.busy)
                    .disabled(self.place(cx).is_none())
                    .on_click(cx.listener(|this, _, window, cx| this.done(window, cx))),
                Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx)),
                None,
                cx,
            ))
    }
}

/// What a family has after a while. Prices for the first few photos would say little.
const AMOUNTS: [u64; 4] = [100_000_000_000, 500_000_000_000, 2_000_000_000_000, 10_000_000_000_000];
const AMOUNT_NAMES: &[&str] = &["100 GB", "500 GB", "2 TB", "10 TB"];

struct ServiceForm {
    purpose: Purpose,
    /// Which of the amounts the prices are for.
    amount: usize,
    offers: Loaded<Vec<Offer>>,
    chosen: Option<(&'static Service, Offer)>,
    fields: Vec<Entity<InputState>>,
    busy: bool,
    trouble: Option<SharedString>,
}

impl ServiceForm {
    /// Starts with prices for a bit more than there is `now`.
    fn new(purpose: Purpose, now: u64, cx: &mut Context<Self>) -> Self {
        let amount = AMOUNTS.iter().position(|amount| *amount > now).unwrap_or(AMOUNTS.len() - 1);
        let mut this = Self {
            purpose,
            amount,
            offers: Loaded::Loading,
            chosen: None,
            fields: Vec::new(),
            busy: false,
            trouble: None,
        };
        this.ask(amount, cx);
        this
    }

    fn ask(&mut self, amount: usize, cx: &mut Context<Self>) {
        self.amount = amount;
        let session = Account::session(cx);
        let bytes = Some(AMOUNTS[amount]);
        Loaded::fetch(cx, |this: &mut Self| &mut this.offers, async move { session.backup_offers(bytes).await });
        cx.notify();
    }

    fn choose(&mut self, service: &'static Service, offer: Offer, window: &mut Window, cx: &mut Context<Self>) {
        self.fields = service
            .questions
            .iter()
            .map(|question| {
                cx.new(|cx| InputState::new(window, cx).placeholder(question.example).masked(question.secret))
            })
            .collect();
        self.trouble = None;
        self.chosen = Some((service, offer));
        cx.notify();
    }

    fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((service, offer)) = self.chosen.as_ref().filter(|_| !self.busy) else { return };
        let answers: Vec<String> = self.fields.iter().map(|field| field.read(cx).value().to_string()).collect();
        match service.place(&answers) {
            Err(words) => self.trouble = Some(words.into()),
            Ok(place) => {
                self.busy = true;
                self.trouble = None;
                self.purpose.use_place(offer.name.clone(), place, window, cx, |this: &mut Self, words| {
                    this.busy = false;
                    this.trouble = Some(words);
                });
            }
        }
        cx.notify();
    }

    fn list(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity().downgrade();
        let style = cx.style();
        let c = style.colors.clone();
        // From frozen places, a photo would take hours to open.
        let usable = |offer: &&Offer| self.purpose == Purpose::Copy || !offer.frozen;
        let offers = self.offers.ready().into_iter().flatten().filter(usable).filter_map(|offer| {
            SERVICES.iter().find(|service| service.id == offer.id).map(|service| (service, offer.clone()))
        });
        let rows: Vec<_> = offers
            .enumerate()
            .map(|(index, (service, offer))| {
                let (back, price) = (backups::price_of_restoring(&offer), backups::price(&offer));
                let (name, costs) = (offer.name.clone(), offer.per_month > 0.0);
                let price = div()
                    .flex()
                    .flex_none()
                    .flex_col()
                    .items_end()
                    .child(div().text_strong(&style).child(price))
                    .when(costs, |this| this.child(div().text_caption(&style).child("a month")));
                FormOption::new(("offer", index), name)
                    .text(format!("{} {back}", service.about))
                    .child(price)
                    .on_click(cx.listener(move |this, _, window, cx| this.choose(service, offer.clone(), window, cx)))
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .text_body(&style)
                    .text_color(c.text_secondary)
                    .child("You pay the provider directly, only for what you use. Prices exclude tax."),
            )
            .child(div().flex().items_center().gap(px(12.)).child(div().text_body(&style).child("Price for")).child(
                Segmented::new("amount", AMOUNT_NAMES, self.amount, move |index, _, cx| {
                    let _ = this.update(cx, |this, cx| this.ask(index, cx));
                }),
            ))
            .child(dialog_content(FormGroup::new().children(rows), window, cx))
            .into_any_element()
    }
}

impl Render for ServiceForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some((service, offer)) = &self.chosen else { return self.list(window, cx) };
        let style = cx.style();
        let site = service.site;
        let fields = service.questions.iter().zip(&self.fields).map(|(question, field)| {
            let field = Field::new(field, question.label).disabled(self.busy);
            if question.secret { field.password() } else { field }
        });
        let fields = FormGroup::new().children(fields.collect::<Vec<_>>());
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(div().text_subtitle(&style).child(offer.name.clone()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_body(&style)
                            .text_color(style.colors.text_secondary)
                            .child(service.steps),
                    )
                    .child(
                        Button::new("site", "Open website")
                            .icon(Icon::Globe)
                            .on_click(move |_, _, cx| cx.open_url(site)),
                    ),
            )
            .child(dialog_content(fields, window, cx))
            .child(smooth("trouble").in_gap(px(16.)).children(
                self.trouble.clone().map(|words| Notice::new(Tone::Critical, "Couldn't connect").text(words)),
            ))
            .child(dialog_buttons(
                Button::new("use-service", if self.purpose == Purpose::Copy { "Start backup" } else { "Start move" })
                    .primary()
                    .busy(self.busy)
                    .on_click(cx.listener(|this, _, window, cx| this.done(window, cx))),
                Button::new("back", "Back").leads_back().on_click(cx.listener(|this, _, _, cx| {
                    this.chosen = None;
                    this.trouble = None;
                    cx.notify();
                })),
                None,
                cx,
            ))
            .into_any_element()
    }
}
