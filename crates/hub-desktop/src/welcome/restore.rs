//! Restoring a home from a backup onto a new hub.

use std::time::Duration;

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, Entity, Task, Window, div, px, relative};
use hub_app::{online, words};
use hub_client::protocol::{Folder, FoundBackup, PlaceConfig, Secret};
use hub_ui::{ActiveStyle, Door, Field, Icon, Notice, StyledText, Tone, high, motion::Appears, progress_ring};
use hub_views::backups::services::{Question, SERVICES, Service};

use super::{
    Ask, Step, Welcome,
    view::{column, heading},
};

/// Where the backup is.
pub enum Source {
    Found(FoundBackup),
    /// Somewhere else that the hub's computer can read.
    Folder,
    /// With what they filled in for it.
    Service(&'static Service, Vec<Entity<InputState>>),
}

impl Welcome {
    pub(super) fn choose_backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Step::SetUp { hub, link } = &self.step {
            let step = Step::Backups { hub: hub.clone(), link: link.clone(), found: None };
            self.go_to(step, window, cx);
        }
    }

    /// Asks the hub again and again, because somebody may be about to connect the disk.
    pub(super) fn look_for_backups(&self, cx: &mut Context<Self>) -> Task<()> {
        let Step::Backups { hub, link, .. } = &self.step else { return Task::ready(()) };
        let (hub, link) = (hub.clone(), link.clone());
        cx.spawn(async move |this, cx| {
            loop {
                let (hub, link) = (hub.clone(), link.clone());
                let look = async move { hub.found_backups(&link).await };
                let Ok(look) = this.update(cx, |_, cx| online(cx, look)) else { return };
                let seen = look.await;
                let shown = this.update(cx, |this, cx| {
                    if let (Step::Backups { found, .. }, Ok(seen)) = (&mut this.step, seen)
                        && found.as_ref() != Some(&seen)
                    {
                        *found = Some(seen);
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    return;
                }
                cx.background_executor().timer(Duration::from_secs(3)).await;
            }
        })
    }

    fn restore_from(&mut self, source: Source, window: &mut Window, cx: &mut Context<Self>) {
        if let Step::Backups { hub, link, .. } | Step::Services { hub, link } = &self.step {
            let step = Step::Restore { hub: hub.clone(), link: link.clone(), source };
            self.go_to(step, window, cx);
        }
    }

    pub(super) fn submit_restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Step::Restore { hub, link, source } = &self.step else { return };
        let (hub, link) = (hub.clone(), link.clone());
        let place = match source {
            Source::Found(backup) => PlaceConfig::Folder(Folder { path: backup.folder.clone() }),
            Source::Folder => {
                let path = self.form.text(Ask::Folder, cx).trim().to_owned();
                if path.is_empty() {
                    return self.complain(Ask::Folder, "Enter the full path of the folder.", window, cx);
                }
                PlaceConfig::Folder(Folder { path: path.into() })
            }
            Source::Service(service, fields) => {
                let answers: Vec<String> = fields.iter().map(|field| field.read(cx).value().to_string()).collect();
                match service.place(&answers) {
                    Ok(place) => place,
                    Err(words) => {
                        self.trouble = Some(format!("{words}.").into());
                        return;
                    }
                }
            }
        };
        let key = self.form.text(Ask::RecoveryKey, cx).trim().to_owned();
        if key.is_empty() {
            return self.complain(Ask::RecoveryKey, "Enter the recovery key.", window, cx);
        }
        if key.chars().filter(|it| it.is_alphanumeric()).count() == RECOVERY_CODE {
            let words = "This is a recovery code for an account. The recovery key for your backups has 14 groups.";
            return self.complain(Ask::RecoveryKey, words, window, cx);
        }
        let used = link.clone();
        let restore = async move { hub.restore(&link, place, Secret::new(key)).await };
        self.wait_for(restore, window, cx, move |this, (hub, restored), window, cx| {
            this.forget_prepared(&used);
            this.form.set(Ask::RecoveryKey, "", window, cx);
            // It is the hub that broke, so the app may know who sits here. Their password works in any case, while the
            // backup can be older than their PIN.
            let mut known = this.people.iter().filter(|known| known.person.hub.key == hub.key());
            this.who = known.next().filter(|_| known.next().is_none()).cloned();
            this.show_sign_in(hub, window, cx);
            this.use_password(window, cx);
            // The hub they were about to set up is gone.
            this.before.clear();
            this.restored = Some(restored);
        });
    }

    pub(super) fn backups(&self, found: Option<&[FoundBackup]>, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let text = "Connect the disk with your backup to the hub's computer, or choose where else it is.";
        let on_disks = found.unwrap_or_default().iter().enumerate().map(|(index, backup)| {
            let (disk, made) = (backup.disk.clone(), words::ago(backup.made));
            let backup = backup.clone();
            let choose = cx.listener(move |this, _, window, cx| {
                this.restore_from(Source::Found(backup.clone()), window, cx);
            });
            Door::new(("backup", index), disk, format!("Last backup {made}")).icon(Icon::Disk).on_click(choose)
        });
        let on_disks: Vec<_> = on_disks.collect();
        let looks = on_disks.is_empty().then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(11.))
                .h(high(20.))
                .text_caption(&style)
                .child(progress_ring("searching", px(14.), cx))
                .child("Looking for a backup on the hub's disks…")
        });
        let elsewhere = [
            Door::new("folder", "Another folder", "Such as a network drive")
                .icon(Icon::Folder)
                .on_click(cx.listener(|this, _, window, cx| this.restore_from(Source::Folder, window, cx))),
            Door::new("cloud", "Cloud service", "Such as Backblaze or Hetzner").icon(Icon::Cloud).on_click(
                cx.listener(|this, _, window, cx| {
                    if let Step::Backups { hub, link, .. } = &this.step {
                        let step = Step::Services { hub: hub.clone(), link: link.clone() };
                        this.go_to(step, window, cx);
                    }
                }),
            ),
        ];
        column()
            .child(heading("Restore from backup", text, cx))
            .child(self.notice(cx))
            .children(looks)
            .child(doors(on_disks.into_iter().chain(elsewhere)))
    }

    pub(super) fn services(&self, cx: &mut Context<Self>) -> Div {
        let services = SERVICES.iter().enumerate().map(|(index, service)| {
            let choose = cx.listener(move |this, _, window, cx| {
                let field = |question: &Question, window: &mut Window, cx: &mut Context<Self>| {
                    cx.new(|cx| InputState::new(window, cx).placeholder(question.example).masked(question.secret))
                };
                let fields: Vec<_> = service.questions.iter().map(|question| field(question, window, cx)).collect();
                let first = fields.first().cloned();
                this.restore_from(Source::Service(service, fields), window, cx);
                if let Some(first) = first {
                    first.update(cx, |field, cx| field.focus(window, cx));
                }
            });
            // The same service can be in several places.
            let (name, city) = service.name.split_once(", ").unwrap_or((service.name, ""));
            let note = match (city, service.id.contains("archive")) {
                (city, true) => format!("{city}. Photos and files take up to two days"),
                (city, false) => city.into(),
            };
            Door::new(("service", index), name, note).icon(Icon::Cloud).on_click(choose)
        });
        let services: Vec<_> = services.collect();
        column()
            .child(heading("Cloud service", "Choose the service your backup is stored with.", cx))
            .child(doors(services))
    }

    pub(super) fn restore(&self, source: &Source, cx: &mut Context<Self>) -> Div {
        let text = match source {
            Source::Found(backup) => format!("From {}, last backup {}.", backup.disk, words::ago(backup.made)),
            Source::Folder => "From a folder on the hub's computer.".into(),
            Source::Service(service, _) => format!("From {}.", service.name),
        };
        let folder = self.field(Ask::Folder, "Full path on the hub's computer").icon(Icon::Folder);
        let questions = match source {
            Source::Service(service, fields) => service.questions.iter().zip(fields).collect(),
            _ => vec![],
        };
        let questions = questions.into_iter().map(|(question, field)| {
            let field = Field::new(field, question.label).disabled(self.busy);
            if question.secret { field.password() } else { field }
        });
        let key = self.field(Ask::RecoveryKey, "Recovery key").icon(Icon::Key);
        let typed = self.form.text(Ask::RecoveryKey, cx);
        column()
            .child(heading("Restore your home", text, cx))
            .child(self.notice(cx))
            .when(matches!(source, Source::Folder), |this| this.child(folder))
            .children(questions)
            .child(match typed.is_empty() {
                true => {
                    key.hint("14 groups of 4 letters and digits. You printed or saved it when you set up the backup.")
                }
                false => key,
            })
            .children((typed.chars().count() > GROUP).then(|| groups(&typed, cx)))
            .child(self.go_on("Restore", cx))
            .children(
                self.busy.then(|| {
                    div().text_caption(&cx.style()).child("This can take a few minutes. Don't turn off the hub.")
                }),
            )
    }

    /// On the page where they sign in to the home that has just come back.
    pub(super) fn restored_notice(&self) -> Option<Notice> {
        let restored = self.restored.as_ref()?;
        let made = words::ago(restored.made);
        let damaged = match restored.damaged {
            0 => String::new(),
            1 => "The latest backup is damaged, so this is the one before. ".into(),
            many => format!("The {many} latest backups are damaged, so this is an older one. "),
        };
        let text = format!(
            "The backup was made {made}. {damaged}Photos and files are restored in the background. If someone has changed a password or signed out a \
             device since then, they have to do it again. Keep the old hub turned off."
        );
        Some(Notice::new(Tone::Info, "Backup restored").text(text))
    }
}

/// Characters in one group of a recovery key.
const GROUP: usize = 4;
/// So long is what gets somebody back into their account. Both are on paper, and it is easy to take the wrong one.
const RECOVERY_CODE: usize = 6 * GROUP;

/// What somebody has typed so far, in rows like the ones they copy it from. The field only has room for the end of it.
fn groups(typed: &str, cx: &App) -> Div {
    let style = cx.style();
    let typed: Vec<char> = typed.chars().filter(|it| it.is_alphanumeric()).collect();
    let groups = typed.chunks(GROUP).map(|group| group.iter().collect::<String>().to_uppercase());
    div()
        .flex()
        .flex_wrap()
        .gap_y(px(4.))
        .font_family(style.mono_font.clone())
        .text_caption(&style)
        .children(groups.map(|group| div().w(relative(1. / 7.)).child(group)))
}

fn doors(doors: impl IntoIterator<Item = Door>) -> Div {
    let doors = doors.into_iter().enumerate().map(|(turn, door)| div().child(door).appears(("place", turn)));
    div().flex().flex_col().gap(px(10.)).children(doors)
}
