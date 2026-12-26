//! Where copies of everything are kept, for whoever takes care of the hub.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, ClipboardItem, Context, Entity, Pixels, SharedString, WeakEntity, Window, div, linear_color_stop,
    linear_gradient, px,
};
use gpui_kit::{App, Focusable};
use hub_app::{Account, Loaded, Part, Section, failure, on_change, online, words};
use hub_client::{
    Error, Session,
    protocol::{Backup, BackupOverview, Disk, Folder, MoveFiles, NewBackup, Offer, PlaceConfig, Role},
};
use hub_ui::{
    ActiveStyle, Button, Card, DetailRows, Details, Field, Icon, Kind, Notice, Segmented, StyledText, Tone,
    close_dialog, dialog_buttons, dialog_content, in_order, motion::Appears, open_dialog, page, page_width, paper,
    progress_ring, pt, row, smooth,
};
use uuid::Uuid;

use crate::{
    restore_points::RestorePoints,
    services::{SERVICES, Service},
};

pub const BACKUPS: Section = Section::new("backups", "Storage and backup", Icon::Server, |window, cx| {
    cx.new(|cx| BackupsPage::new(window, cx)).into()
})
.parts(&[
    Part::of("Restore points", Icon::History),
    Part::of("Recovery key", Icon::Key),
    Part::of("Backups", Icon::Server),
])
.setting()
.for_administrators();

/// With less room than this the places are below each other.
const THREE_BESIDE_EACH_OTHER: Pixels = px(620.);

struct BackupsPage {
    overview: Loaded<BackupOverview>,
    offers: Loaded<Vec<Offer>>,
    /// Shown only after it was asked for.
    key: Option<SharedString>,
    copied: bool,
    /// The one somebody wants to stop using, until they are sure.
    leaving: Option<Uuid>,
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
            key: None,
            copied: false,
            leaving: None,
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
        let answer = online(cx, call(Account::session(cx)));
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.trouble = None;
                match answer {
                    Ok(answer) => then(this, answer),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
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

    /// The first thing to know: is everything safe?
    fn verdict(&self, overview: &BackupOverview) -> (Icon, bool, &'static str, String) {
        let good = |on_a_disk: bool| {
            overview.backups.iter().any(|it| it.on_a_disk == on_a_disk && is_good(it) && !it.beside_the_hub)
        };
        let troubled = overview.backups.iter().any(|it| it.state.problem.is_some());
        let home = &overview.home;
        if let Some(problem) = &home.problem {
            let (title, text) = match home.moving {
                Some(_) => ("Moving your files is paused", "The hub retries every minute."),
                None => ("Can't access your files", "They'll be available when it's connected again."),
            };
            return (Icon::Warning, false, title, format!("{}. {text}", words::capital(problem)));
        }
        if let Some(returning) = &overview.returning {
            let text = format!(
                "{} of {} restored. You can keep using the hub.",
                words::count(returning.done),
                files(returning.total)
            );
            return (Icon::Download, true, "Restoring your files", text);
        }
        if overview.lost > 0 {
            let text = match overview.backups.iter().any(|it| it.frozen) {
                true => "A backup may have them.",
                false => "No connected backup has them. If you have another disk with a backup, connect it.",
            };
            return (
                Icon::Warning,
                false,
                "Some files are damaged or missing",
                format!("{}. {text}", files(overview.lost)),
            );
        }
        if troubled {
            let text = "Your files are fine, but a backup isn't up to date. See below.";
            return (Icon::Warning, false, "A backup needs attention", text.into());
        }
        match (good(true), good(false)) {
            (true, true) => {
                let text = "Your data is on the hub, on another disk and in the cloud.";
                (Icon::Shield, true, "Fully backed up", text.into())
            }
            (true, false) => {
                let text = "Add a cloud backup to protect against fire and theft.";
                (Icon::Shield, true, "Backed up to a disk", text.into())
            }
            (false, true) => {
                let text = "Add a backup on another disk to restore files faster.";
                (Icon::Shield, true, "Backed up to the cloud", text.into())
            }
            _ if overview.backups.iter().any(|it| it.beside_the_hub && is_good(it)) => {
                let text = "It won't help if the disk fails. Use a separate disk.";
                (Icon::Shield, false, "The backup is on the same disk", text.into())
            }
            _ if !overview.backups.is_empty() => {
                let text = "This can take a while. You can keep using the hub.";
                (Icon::Upload, true, "Creating the first backup", text.into())
            }
            _ if !home.on_a_disk => {
                let text = "Your files are in the cloud, but names, albums, chats and calendars are only on the hub. \
                            A backup includes them.";
                (Icon::Shield, false, "Partly backed up", text.into())
            }
            _ => {
                let text = "If the hub breaks or gets stolen, you lose everything on it. Setting up a backup takes \
                            two minutes.";
                (Icon::Shield, false, "No backup", text.into())
            }
        }
    }

    /// One of the places. In a narrow window it is a line, with a line for each of the others below it.
    fn station(&self, place: Station, is_line: bool, cx: &mut Context<Self>) -> AnyElement {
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
            .map(|this| match place.lit {
                true => this
                    .bg(c.accent)
                    .border_color(c.selected_border)
                    .shadow(vec![gpui_kit::BoxShadow {
                        color: c.accent.opacity(0.45),
                        blur_radius: px(26.),
                        offset: gpui_kit::point(px(0.), px(0.)),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .child(place.icon.size(px(24.)).text_color(c.on_accent)),
                false => this
                    .bg(c.control)
                    .border_color(c.control_border)
                    .child(place.icon.size(px(24.)).text_color(c.text_tertiary)),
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
            .child(div().text_subtitle(&style).child(place.title))
            .child(div().pt(px(4.)).text_body(&style).text_color(c.text_secondary).child(place.text))
            .children(progress);
        let action = place.action.map(|action| div().flex().flex_none().child(action));
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .rounded(radius)
            .child(paper(radius))
            .when(place.lit, |this| {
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
        let of = |on_a_disk: bool| overview.backups.iter().filter(|it| it.on_a_disk == on_a_disk).collect::<Vec<_>>();
        let text = |backups: &[&Backup], none: String| match backups {
            [] => none,
            [one] => one.name.clone(),
            more => format!("{} backups", more.len()),
        };
        let cheapest = self.offers.ready().and_then(|offers| offers.iter().find(|offer| offer.id != "home"));
        let (mut disks, clouds) = (of(true), of(false));
        disks.retain(|it| !it.beside_the_hub);
        let none = cheapest.map_or("Protects against fire and theft.".to_owned(), |offer| {
            format!("Protects against fire and theft. {} for your current files.", capital_price(offer))
        });
        let place = &overview.home;
        let home = Station {
            icon: match (place.own, place.on_a_disk) {
                (true, _) => Icon::Home,
                (false, true) => Icon::Disk,
                (false, false) => Icon::Cloud,
            },
            lit: place.problem.is_none(),
            title: if place.own { "On the hub".into() } else { place.name.clone() },
            text: match &place.moving {
                Some(moving) => format!("Moving from {}", moving.from),
                None => format!("{}, {}", files(overview.files), words::size(overview.bytes as i64)),
            },
            // Until it knows how much there is, nothing has arrived.
            progress: place.moving.as_ref().map(|it| it.done as f32 / it.total.max(1) as f32),
            action: Some(match place.moving {
                Some(_) => Button::new("turn-around", "Cancel move").on_click(cx.listener(|this, _, _, cx| {
                    this.call(cx, async move |session: Session| session.turn_files_around().await, |_, ()| {});
                })),
                None => Button::new("choose-home", "Move files")
                    .on_click(cx.listener(|this, _, window, cx| this.choose_home(window, cx))),
            }),
        };
        let disk = Station {
            icon: Icon::Disk,
            lit: disks.iter().any(|it| is_good(it) && !it.beside_the_hub),
            title: "Another disk".into(),
            progress: None,
            text: text(&disks, "A USB disk or a second internal disk.".into()),
            action: disks.is_empty().then(|| {
                Button::new("choose-disk", "Choose disk")
                    .primary()
                    .on_click(cx.listener(|this, _, window, cx| this.choose_disk(window, cx)))
            }),
        };
        let cloud = Station {
            icon: Icon::Cloud,
            lit: clouds.iter().any(|it| is_good(it)),
            title: "Cloud".into(),
            progress: None,
            text: text(&clouds, none),
            action: clouds.is_empty().then(|| {
                Button::new("choose-service", "Compare prices")
                    .on_click(cx.listener(|this, _, window, cx| this.choose_service(window, cx)))
            }),
        };
        let is_line = room < THREE_BESIDE_EACH_OTHER;
        let stations = [home, disk, cloud].into_iter().enumerate();
        let stations: Vec<_> = stations
            .map(|(turn, station)| {
                let station = self.station(station, is_line, cx);
                let place = div().flex().min_w_0().when(!is_line, |this| this.flex_1()).child(station);
                place.appears(("station", turn))
            })
            .collect();
        let places = div().flex().gap(if is_line { px(12.) } else { px(16.) });
        places.when(is_line, |this| this.flex_col()).children(stations).into_any_element()
    }

    fn backup(&self, backup: &Backup, first: bool, running: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let id = backup.id;
        let state = &backup.state;
        if self.leaving == Some(id) {
            let actions = vec![
                Button::new("leave", "Stop backup")
                    .primary()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.leaving = None;
                        this.call(cx, async move |session| session.remove_backup(id).await, |_, ()| {});
                    }))
                    .into_any_element(),
                Button::cancel("stay")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.leaving = None;
                        cx.notify();
                    }))
                    .into_any_element(),
            ];
            let text = "Existing backup files aren't deleted, and the recovery key still opens them.";
            return row(
                Icon::Warning.size(px(20.)).text_color(c.waiting_text),
                format!("Stop backing up to {}?", backup.name),
                text,
                actions,
                first,
                cx,
            )
            .into_any_element();
        }
        // Restoring brings back everything as it was then.
        let text = match (&state.problem, state.databases_at) {
            _ if let Some(from) = state.waits_until => format!(
                "The next backup is on {}, in case the old hub is still on. If you've turned it off, select Back up now",
                words::until(from)
            ),
            (Some(problem), Some(then)) if state.waiting > 0 => {
                let left = match state.waiting {
                    1 => "1 file isn't".into(),
                    many => format!("{} files aren't", words::count(many)),
                };
                format!("{left} backed up. {problem}. Last backup {}", words::ago(then))
            }
            (Some(problem), Some(then)) => format!("{problem}. Last backup {}", words::ago(then)),
            (Some(problem), None) => problem.clone(),
            (None, Some(then)) if state.waiting > 0 => {
                format!(
                    "{}, {} pending. Last backup {}",
                    copied(state.files),
                    words::count(state.waiting),
                    words::ago(then)
                )
            }
            (None, Some(then)) => format!("{}. Last backup {}", copied(state.files), words::ago(then)),
            (None, None) => format!("{} so far", copied(state.files)),
        };
        let front = match (&state.problem, running) {
            (Some(_), _) => Icon::Warning.size(px(20.)).text_color(c.critical).into_any_element(),
            (_, true) => progress_ring(("copying", id.as_u128() as usize), px(20.), cx).into_any_element(),
            _ => Icon::Success.size(px(20.)).text_color(c.text_secondary).into_any_element(),
        };
        let more = Button::icon_only(("remove", id.as_u128() as usize), Icon::Delete, "Remove backup")
            .kind(Kind::Subtle)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.leaving = Some(id);
                cx.notify();
            }));
        row(front, format!("{}, {}", backup.name, backup.place), text, vec![more.into_any_element()], first, cx)
            .into_any_element()
    }

    fn places(&self, overview: &BackupOverview, cx: &mut Context<Self>) -> Option<AnyElement> {
        if overview.backups.is_empty() {
            return None;
        }
        let style = cx.style();
        let running = overview.running;
        let head = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(20.))
            .pt(px(16.))
            .pb(px(6.))
            .child(div().flex_1().text_subtitle(&style).child("Backups"))
            .child(
                Button::new("another-disk", "Add disk")
                    .kind(Kind::Subtle)
                    .icon(Icon::Disk)
                    .on_click(cx.listener(|this, _, window, cx| this.choose_disk(window, cx))),
            )
            .child(
                Button::new("another-service", "Add cloud service")
                    .kind(Kind::Subtle)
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
        // A disk at home belongs to nobody else.
        let is_away = overview.backups.iter().any(|it| !it.on_a_disk);
        let details = DetailRows::new()
            .lines("Schedule", ["Every 6 hours, and within an hour after files are added or deleted"])
            .lines("Includes", ["Files, photos, chats, calendars, emails and accounts of everyone at home"])
            .lines(
                "Encryption",
                ["Encrypted on the hub before anything is copied. Only the recovery key opens a backup"],
            )
            .lines("Checks", ["Every file is read once a month. Damaged files are repaired from another copy"])
            .lines(
                "Provider",
                is_away.then_some("Sees the number, size and date of the encrypted files, and nothing else"),
            );
        Some(Card::new().flush().child(head).child(rows).child(Details::new("details", details)).into_any_element())
    }

    /// What happens to every file, wherever it is.
    fn storage(overview: &BackupOverview) -> impl IntoElement + use<> {
        let home = &overview.home;
        let details = DetailRows::new()
            .lines("Location", [home.place.clone()])
            .lines("Encryption", ["Every file is encrypted with its own key before it's stored, on the hub too"])
            .lines("Checks", ["Every file is read once a month. Damaged files are repaired from a backup"])
            .lines("Trash", ["Deleted files are kept for 30 days"])
            .lines(
                "Provider",
                (!home.on_a_disk).then_some("Sees the number, size and date of the encrypted files, and nothing else"),
            );
        Card::new().flush().child(Details::new("storage", details).alone("File storage"))
    }

    fn recovery_key(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let is_owner = cx.global::<Account>().me.role == Role::Owner;
        let mut words = if is_owner {
            "You need this key to restore a backup if the hub is lost. Write it down and keep it somewhere safe. \
             Without it, nobody can open your backups."
        } else {
            "This key is needed to restore a backup if the hub is lost. It opens everyone's private data too, so only \
             the hub's owner can see it."
        }
        .to_owned();
        let elsewhere = self.overview.ready().and_then(|all| all.backups.iter().find(|backup| !backup.on_a_disk));
        if let Some(backup) = elsewhere.filter(|_| is_owner) {
            words += &format!(" Write down your sign-in details for {}, too.", backup.name);
        }
        let button = match &self.key {
            None if !is_owner => None,
            None => {
                Some(Button::new("show-key", "Show key").icon(Icon::Eye).on_click(cx.listener(|this, _, _, cx| {
                    this.call(
                        cx,
                        async move |session: Session| session.recovery_key().await,
                        |this, key| this.key = Some(key.key.expose().to_owned().into()),
                    );
                })))
            }
            Some(_) => {
                Some(Button::new("hide-key", "Hide key").icon(Icon::Lock).on_click(cx.listener(|this, _, _, cx| {
                    this.key = None;
                    this.copied = false;
                    cx.notify();
                })))
            }
        };
        let head = div()
            .flex()
            .items_center()
            .gap(px(16.))
            .child(Icon::Key.size(px(20.)).text_color(c.accent_text))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_subtitle(&style).child("Recovery key"))
                    .child(div().pt(px(4.)).text_body(&style).text_color(c.text_secondary).child(words)),
            )
            .children(button);
        let key = self.key.clone().map(|key| {
            let groups: Vec<SharedString> = key.split('-').map(|group| group.to_owned().into()).collect();
            let group = |group: SharedString| {
                div()
                    .w(px(68.))
                    .py(px(7.))
                    .flex()
                    .justify_center()
                    .rounded(px(9.))
                    .bg(c.control)
                    .border_1()
                    .border_color(c.control_border)
                    .font_family(style.mono_font.clone())
                    .text_as_large_as(pt(16.))
                    .child(group)
            };
            div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .pt(px(8.))
                .child(div().flex().flex_wrap().max_w(px(530.)).gap(px(8.)).children(groups.into_iter().map(group)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(
                            Button::new("copy-key", if self.copied { "Copied" } else { "Copy" })
                                .icon(if self.copied { Icon::Check } else { Icon::Copy })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(key.to_string()));
                                    this.copied = true;
                                    cx.notify();
                                })),
                        )
                        .child(div().text_caption(&style).child("Keep it on paper, not in an email or in the cloud.")),
                )
        });
        Card::new().child(head).children(key).into_any_element()
    }
}

struct Station {
    icon: Icon,
    /// There is a good copy.
    lit: bool,
    title: String,
    text: String,
    /// How much of something has arrived, from 0 to 1.
    progress: Option<f32>,
    action: Option<Button>,
}

fn is_good(backup: &Backup) -> bool {
    backup.state.succeeded_at.is_some() && backup.state.problem.is_none()
}

fn files(count: u64) -> String {
    if count == 1 { "1 file".into() } else { format!("{count} files") }
}

fn copied(count: u64) -> String {
    if count == 1 { "1 file backed up".into() } else { format!("{count} files backed up") }
}

/// Money with its sign, never less than there is to pay.
fn money(amount: f64, currency: &str) -> String {
    let sign = match currency {
        "USD" => "$",
        "EUR" => "€",
        other => return format!("{amount:.2} {other}"),
    };
    match amount {
        0.0 => "free".into(),
        ..0.01 => format!("less than {sign}0.01"),
        _ => format!("{sign}{amount:.2}"),
    }
}

fn capital_price(offer: &Offer) -> String {
    match offer.per_month {
        0.0 => "Free".into(),
        amount => words::capital(&format!("{} a month", money(amount, &offer.currency))),
    }
}

impl Render for BackupsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let purpose = "Where your files and backups are stored. Everything is encrypted.";
        let Some(overview) = self.overview.ready().cloned() else {
            return page("backups", BACKUPS.name, purpose, self.overview.show(cx, |_| div().into_any_element()), cx);
        };
        let (icon, good, title, text) = self.verdict(&overview);
        let color = if good { style.colors.text_secondary } else { style.colors.waiting_text };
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
                div()
                    .min_w_0()
                    .child(div().text_title(&style).child(title))
                    .child(div().text_body(&style).text_color(style.colors.text_secondary).child(text)),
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
                .child(self.recovery_key(cx))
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
                Self::Copy => session.add_backup(&NewBackup { name, place }).await.map(drop),
                Self::Home => session.move_files(&MoveFiles { name, place: Some(place) }).await,
            }
        });
        finish(done, window, cx, failed);
    }
}

fn finish<V: 'static>(
    done: impl Future<Output = Result<(), Error>> + 'static,
    window: &mut Window,
    cx: &mut Context<V>,
    failed: impl FnOnce(&mut V, SharedString) + 'static,
) {
    cx.spawn_in(window, async move |this: WeakEntity<V>, cx| {
        let done = done.await;
        this.update_in(cx, |this, window, cx| match done {
            Ok(()) => close_dialog(window, cx),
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
        let done = online(cx, async move { session.move_files(&MoveFiles { name: String::new(), place: None }).await });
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
            option(("home", n), false, &style)
                .child(icon.size(px(20.)).text_color(c.text_secondary))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_strong(&style).child(title))
                        .child(div().text_caption(&style).child(text)),
                )
                .child(Icon::ChevronRight.size(px(16.)).text_color(c.text_tertiary))
        };
        let now = self.now;
        let disk = choice(1, Icon::Disk, "Another disk", "A larger disk or a network drive").on_click(cx.listener(
            |_, _, window, cx| {
                open_dialog(
                    "Move files to another disk",
                    px(540.),
                    move |window, cx| cx.new(|cx| DiskForm::new(Purpose::Home, window, cx)),
                    window,
                    cx,
                );
                close_dialog(window, cx);
            },
        ));
        let service = choice(2, Icon::Cloud, "Cloud service", "Unlimited space for a monthly fee").on_click(
            cx.listener(move |_, _, window, cx| {
                open_dialog(
                    "Move files to a cloud service",
                    px(600.),
                    move |_, cx| cx.new(|cx| ServiceForm::new(Purpose::Home, now, cx)),
                    window,
                    cx,
                );
                close_dialog(window, cx);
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
            .child(div().flex().flex_col().gap(px(8.)).children(home).child(disk).child(service))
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

/// Something to pick from a list in a dialog.
fn option(id: (&'static str, usize), chosen: bool, style: &hub_ui::Style) -> gpui_kit::Stateful<gpui_kit::Div> {
    let c = &style.colors;
    div()
        .id(id)
        .role(gpui_kit::Role::RadioButton)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(14.))
        .px(px(16.))
        .py(px(12.))
        .rounded(style.metrics.card_radius)
        .border_1()
        .border_color(if chosen { c.accent } else { c.control_border })
        .bg(if chosen { c.selected } else { c.control })
        .when(!chosen, |this| this.hover(|this| this.bg(c.control_hover)))
}

impl DiskForm {
    /// Not everything is a disk of its own: a drive in the network, for example, or a folder another program copies.
    fn other_folder(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = style.colors.clone();
        let chosen = self.chosen == Some(Spot::Folder);
        let row = option(("other-folder", 0), chosen, &style)
            .on_click(cx.listener(|this, _, window, cx| {
                if this.chosen != Some(Spot::Folder) {
                    this.chosen = Some(Spot::Folder);
                    window.focus(&this.folder.focus_handle(cx), cx);
                    cx.notify();
                }
            }))
            .child(Icon::Folder.size(px(20.)).text_color(c.text_secondary))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_strong(&style).child("Other folder"))
                    .child(div().text_caption(&style).child("Such as a network drive or a synced folder")),
            );
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(row)
            .when(chosen, |this| this.child(Field::new(&self.folder, "Full path on the hub's computer")))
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
                    let bytes = words::size(disk.bytes as i64);
                    let room = match disk.free {
                        Some(free) => format!("{} free of {bytes}", words::size(free as i64)),
                        None => {
                            format!("{bytes}. In use on the hub's computer. Choosing it makes it unavailable there")
                        }
                    };
                    let text = format!(
                        "{room}{}",
                        if disk.holds_the_hub {
                            ". The hub is on this disk, so this won't help if it fails"
                        } else {
                            ""
                        }
                    );
                    option(("disk", index), self.chosen == Some(Spot::Disk(index)), &style)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.chosen = Some(Spot::Disk(index));
                            cx.notify();
                        }))
                        .child(Icon::Disk.size(px(20.)).text_color(c.text_secondary))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(div().text_strong(&style).child(disk.name.clone()))
                                .child(div().text_caption(&style).child(text)),
                        )
                        .when(disk.holds_the_hub, |this| {
                            this.child(Icon::Warning.size(px(16.)).text_color(c.waiting_text))
                        })
                });
                let rows: Vec<_> = rows.collect();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .children(rows)
                    .when(only_home, |this| {
                        this.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .pt(px(6.))
                                .child(progress_ring("waiting", px(16.), cx))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_body(&style)
                                        .text_color(c.text_secondary)
                                        .child("Connect a USB disk to the hub's computer to see it here."),
                                ),
                        )
                    })
                    .into_any_element()
            }
        };
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(div().text_body(&style).text_color(c.text_secondary).child(words))
            .child(div().flex().flex_col().gap(px(8.)).child(list).child(self.other_folder(cx)))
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
                let back = match offer.full_restore {
                    0.0 => "Free to restore.".to_owned(),
                    amount => format!("{} for a full restore.", money(amount, &offer.currency)),
                };
                let price = money(offer.per_month, &offer.currency);
                let (name, frozen, costs) = (offer.name.clone(), offer.frozen, offer.per_month > 0.0);
                option(("offer", index), false, &style)
                    .on_click(cx.listener(move |this, _, window, cx| this.choose(service, offer.clone(), window, cx)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(div().text_strong(&style).child(name))
                                    .when(frozen, |this| {
                                        this.child(
                                            div()
                                                .px(px(8.))
                                                .rounded_full()
                                                .bg(c.selected)
                                                .text_caption(&style)
                                                .text_color(c.accent_text)
                                                .child("Archive storage"),
                                        )
                                    }),
                            )
                            .child(div().text_caption(&style).child(format!("{} {back}", service.about))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .flex_col()
                            .items_end()
                            .child(div().text_subtitle(&style).child(price))
                            .when(costs, |this| this.child(div().text_caption(&style).child("a month"))),
                    )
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
            .child(dialog_content(div().flex().flex_col().gap(px(8.)).children(rows), window, cx))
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
        let fields = div().flex().flex_col().gap(px(14.)).children(fields.collect::<Vec<_>>());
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
                Button::new("back", "Back").on_click(cx.listener(|this, _, _, cx| {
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
