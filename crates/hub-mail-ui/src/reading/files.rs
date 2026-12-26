//! What came with a mail: photos and letters as small pictures that open in the app, and everything else as a card.

use std::{path::PathBuf, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, Context, ObjectFit, PathPromptOptions, Role, SharedString, Window, div, img, px};
use hub_app::{Account, open, words::size};
use hub_client::{
    Error,
    protocol::{
        Audience, Destination,
        mail::{Mail, MailFile},
    },
};
use hub_ui::{ActiveStyle, Button, FileIcon, Icon, Kind, Picked, StyledText, Tone, menu, motion::Rise};
use uuid::Uuid;

use super::{Busy, Reading};
use crate::{
    looks::Sheet,
    viewer::{Did, Viewer},
};

/// A small picture, and what is below it.
const WIDE: f32 = 190.;
const HIGH: f32 = 124.;
const STRIP: f32 = 46.;
/// Around the first page of a letter, which is cut off below.
const MARGIN: f32 = 16.;

/// Where somebody wants their files.
#[derive(Clone, Copy)]
enum Place {
    Hub,
    Computer,
}

const PLACES: [Place; 2] = [Place::Hub, Place::Computer];

fn places() -> Vec<Picked> {
    vec![Picked::from("Save to your files").icon(Icon::Folder), Picked::from("Download").icon(Icon::Download)]
}

impl Reading {
    /// Shows it here if the app can, and in another program if not.
    fn look_at(&mut self, mail: &Mail, file: &MailFile, window: &mut Window, cx: &mut Context<Self>) {
        let files: Vec<_> = mail.files.iter().filter(|file| self.can_show(mail.id, file, cx)).cloned().collect();
        let Some(at) = files.iter().position(|one| one.index == file.index) else {
            return self.open_file(mail.id, file, window, cx);
        };
        self.said = None;
        let id = mail.id;
        let viewer = cx.new(|cx| Viewer::new(id, files, at, window, cx));
        let does = cx.subscribe_in(&viewer, window, move |this, _, did: &Did, window, cx| match did {
            Did::Closed => {
                (this.viewer, this.said) = (None, None);
                cx.notify();
            }
            Did::Keep(file) => this.save(id, vec![file.clone()], Place::Hub, window, cx),
            Did::Download(file) => this.save(id, vec![file.clone()], Place::Computer, window, cx),
            Did::Open(file) => this.open_file(id, file, window, cx),
        });
        self.viewer = Some((viewer, does));
        cx.notify();
    }

    /// A file that is damaged or locked has nothing to look at.
    fn can_show(&self, mail: Uuid, file: &MailFile, cx: &mut Context<Self>) -> bool {
        let sheet = Sheet { mail, file: file.index, page: 0, is_large: false };
        file.has_look() && !self.looks.read(cx).has_failed(sheet)
    }

    fn open_file(&mut self, mail: Uuid, file: &MailFile, window: &mut Window, cx: &mut Context<Self>) {
        if !open::can_open(&file.name) {
            return self.save(mail, vec![file.clone()], Place::Computer, window, cx);
        }
        let (session, index) = (Account::session(cx), file.index);
        let fetch = async move |path: PathBuf| {
            let content = session.mail_file(mail, index).await?;
            tokio::fs::write(path, content).await.map_err(|error| Error::Disk(error.into()))
        };
        // Each file of a mail has a place of its own.
        let id = Uuid::from_u128(mail.as_u128() ^ (u128::from(index) + 1));
        let opened = open::open(id, &file.name, fetch, cx);
        self.wait_for(opened, cx);
    }

    fn save(&mut self, mail: Uuid, files: Vec<MailFile>, to: Place, window: &mut Window, cx: &mut Context<Self>) {
        match to {
            Place::Hub => self.keep(mail, files, window, cx),
            Place::Computer => self.download(mail, files, window, cx),
        }
    }

    fn keep(&mut self, mail: Uuid, files: Vec<MailFile>, window: &mut Window, cx: &mut Context<Self>) {
        let call = async move |session: hub_client::Session| {
            let to = Destination { space: Audience::Private, parent: None };
            let mut names = Vec::new();
            for file in files {
                names.push(session.keep_mail_file(mail, file.index, &to).await?.name);
            }
            Ok(names)
        };
        let done = |this: &mut Self, names: Vec<String>, _: &mut Window, _: &mut Context<Self>| {
            this.said = Some((Tone::Success, format!("Saved {} to your files.", said_of(&names)).into()));
        };
        self.ask(Busy::Opening, call, done, window, cx);
    }

    /// Asks where on this computer they should go.
    fn download(&mut self, mail: Uuid, files: Vec<MailFile>, window: &Window, cx: &mut Context<Self>) {
        let home = std::env::home_dir().unwrap_or_default();
        let folder = Some(home.join("Downloads")).filter(|folder| folder.is_dir()).unwrap_or(home);
        let paths = match files.as_slice() {
            [file] => {
                let asked = cx.prompt_for_new_path(&folder, Some(&open::safe_name(&file.name)));
                cx.spawn(async move |_, _| Some(vec![asked.await.ok()?.ok()??]))
            }
            files => {
                let names: Vec<_> = files.iter().map(|file| open::safe_name(&file.name)).collect();
                let asked = cx.prompt_for_paths(PathPromptOptions {
                    files: false,
                    directories: true,
                    multiple: false,
                    prompt: Some("Download here".into()),
                });
                cx.spawn(async move |_, _| {
                    let folder = asked.await.ok()?.ok()??.into_iter().next()?;
                    Some(free_paths(&folder, &names))
                })
            }
        };
        let session = Account::session(cx);
        cx.spawn_in(window, async move |this, cx| {
            let Some(paths) = paths.await else { return };
            let fetch = async move |_| {
                let mut names = Vec::new();
                for (file, path) in files.into_iter().zip(paths) {
                    let content = session.mail_file(mail, file.index).await?;
                    tokio::fs::write(path, content).await.map_err(|error| Error::Disk(error.into()))?;
                    names.push(file.name);
                }
                Ok(names)
            };
            let done = |this: &mut Self, names: Vec<String>, _: &mut Window, _: &mut Context<Self>| {
                this.said = Some((Tone::Success, format!("Downloaded {}.", said_of(&names)).into()));
            };
            let _ = this.update_in(cx, |this, window, cx| this.ask(Busy::Opening, fetch, done, window, cx));
        })
        .detach();
    }

    // Drawing

    pub(super) fn files(&self, mail: &Mail, turn: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        if mail.files.is_empty() {
            return None;
        }
        let (seen, others): (Vec<_>, Vec<_>) = mail.files.iter().partition(|file| self.can_show(mail.id, file, cx));
        let seen: Vec<_> = seen.into_iter().map(|file| self.tile(mail, turn, file, cx)).collect();
        let others: Vec<_> = others.into_iter().map(|file| self.card(mail, turn, file, cx)).collect();
        let row = |files: Vec<AnyElement>| div().flex().flex_wrap().gap(px(10.)).children(files);
        let files = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .when(mail.files.len() > 1, |this| this.child(self.all_files(mail, turn, cx)))
            .when(!seen.is_empty(), |this| this.child(row(seen)))
            .when(!others.is_empty(), |this| this.child(row(others)));
        Some(files.into_any_element())
    }

    /// How many there are, and something to do with all of them.
    fn all_files(&self, mail: &Mail, turn: usize, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let whole: u64 = mail.files.iter().map(|file| file.size).sum();
        let button = Button::new(("save-all", turn), "Save all").kind(Kind::Subtle).icon(Icon::Download);
        let (this, id, files) = (cx.weak_entity(), mail.id, mail.files.clone());
        let save = menu(("save-all-menu", turn), button, Anchor::TopLeft, places(), move |index, window, cx| {
            let _ = this.update(cx, |this, cx| this.save(id, files.clone(), PLACES[index], window, cx));
        });
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(div().text_caption(&style).child(format!(
                "{} attachments, {}",
                mail.files.len(),
                size(whole.cast_signed())
            )))
            .child(save)
            .into_any_element()
    }

    /// To have it on this computer or in the hub.
    fn save_menu(&self, mail: Uuid, file: &MailFile, id: &SharedString, cx: &mut Context<Self>) -> AnyElement {
        let button = Button::icon_only(SharedString::from(format!("{id}-more")), Icon::ChevronDown, "Save");
        let (this, file) = (cx.weak_entity(), file.clone());
        let id = SharedString::from(format!("{id}-menu"));
        menu(id, button, Anchor::TopRight, places(), move |index, window, cx| {
            let _ = this.update(cx, |this, cx| this.save(mail, vec![file.clone()], PLACES[index], window, cx));
        })
        .into_any_element()
    }

    /// A photo, or the top of a letter.
    fn tile(&self, mail: &Mail, turn: usize, file: &MailFile, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let radius = style.metrics.card_radius;
        let id = SharedString::from(format!("file-{turn}-{}", file.index));
        let sheet = Sheet { mail: mail.id, file: file.index, page: 0, is_large: false };
        let picture = self.looks.update(cx, |looks, cx| looks.picture(sheet, cx));
        let stage = div().relative().flex().justify_center().w_full().h(px(HIGH)).overflow_hidden();
        let stage = match picture {
            None => stage.items_center().child(FileIcon::of(&file.name).size(px(34.))).into_any_element(),
            Some(photo) if file.is_photo() => {
                let photo = img(photo).size_full().object_fit(ObjectFit::Cover).rounded_t(radius - px(1.));
                stage.child(photo).rise_for(APPEARS, 0., format!("{id}-look"), 0).into_any_element()
            }
            Some(page) => {
                let shape = page.size(0);
                let wide = WIDE - 2. * MARGIN;
                let tall = wide * shape.height.0 as f32 / shape.width.0.max(1) as f32;
                let paper = div()
                    .absolute()
                    .top(px(MARGIN).max(px((HIGH - tall) / 2.)))
                    .w(px(wide))
                    .h(px(tall))
                    .bg(gpui_kit::white())
                    .shadow_sm()
                    .child(img(page).size_full());
                stage.child(paper).rise_for(APPEARS, 0., format!("{id}-look"), 0).into_any_element()
            }
        };
        let (shown, this_file) = (mail.clone(), file.clone());
        div()
            .id(id.clone())
            .role(Role::Button)
            .aria_label(format!("Open {}", file.name))
            .flex()
            .flex_col()
            .w(px(WIDE))
            .rounded(radius)
            .bg(c.subtle_hover)
            .border_1()
            .border_color(c.card_border)
            .hover(|this| this.border_color(c.accent))
            .on_click(cx.listener(move |this, _, window, cx| this.look_at(&shown, &this_file, window, cx)))
            .child(stage)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(STRIP))
                    .pl(px(10.))
                    .pr(px(3.))
                    .rounded_b(radius - px(1.))
                    .bg(c.on_pane(c.card))
                    .border_t_1()
                    .border_color(c.card_border)
                    .child(FileIcon::of(&file.name).size(px(20.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().text_body(&style).child(file.name.clone()))
                            .child(div().text_caption(&style).child(size(file.size.cast_signed()))),
                    )
                    .child(self.save_menu(mail.id, file, &id, cx)),
            )
            .into_any_element()
    }

    fn card(&self, mail: &Mail, turn: usize, file: &MailFile, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let id = SharedString::from(format!("file-{turn}-{}", file.index));
        let note = match open::is_program(&file.name) {
            true => format!("Program, {}. Only download it if you trust the sender", size(file.size.cast_signed())),
            false => size(file.size.cast_signed()),
        };
        let more = self.save_menu(mail.id, file, &id, cx);
        let (mail, opens) = (mail.id, file.clone());
        div()
            .flex()
            .items_center()
            .pr(px(4.))
            .rounded(style.metrics.card_radius)
            .bg(c.card)
            .border_1()
            .border_color(c.card_border)
            .child(
                div()
                    .id(id)
                    .role(Role::Button)
                    .aria_label(format!("Open {}", file.name))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .max_w(px(280.))
                    .pl(px(12.))
                    .pr(px(6.))
                    .py(px(9.))
                    .rounded(style.metrics.card_radius)
                    .hover(|this| this.bg(c.subtle_hover))
                    .on_click(cx.listener(move |this, _, window, cx| this.open_file(mail, &opens, window, cx)))
                    .child(FileIcon::of(&file.name).size(px(26.)))
                    .child(
                        div()
                            .min_w_0()
                            .child(div().truncate().text_body(&style).child(file.name.clone()))
                            .child(div().text_caption(&style).child(note)),
                    ),
            )
            .child(more)
            .into_any_element()
    }
}

const APPEARS: Duration = Duration::from_millis(160);

fn said_of(names: &[String]) -> String {
    match names {
        [name] => format!("“{name}”"),
        names => format!("{} attachments", names.len()),
    }
}

/// A place for each of them in a folder, without writing over anything.
fn free_paths(folder: &std::path::Path, names: &[String]) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = Vec::new();
    for name in names {
        let (stem, ending) = match name.rsplit_once('.') {
            Some((stem, ending)) => (stem, format!(".{ending}")),
            None => (name.as_str(), String::new()),
        };
        let others = (2..).map(|count| folder.join(format!("{stem} ({count}){ending}")));
        let free =
            std::iter::once(folder.join(name)).chain(others).find(|path| !path.exists() && !paths.contains(path));
        paths.extend(free);
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_with_the_same_name_do_not_replace_each_other() {
        let folder = std::env::temp_dir().join(format!("hub-mail-files-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("photo.jpg"), "there already").unwrap();
        let names = ["photo.jpg", "photo.jpg", "README"].map(str::to_owned);
        let paths = free_paths(&folder, &names);
        assert_eq!(paths, ["photo (2).jpg", "photo (3).jpg", "README"].map(|name| folder.join(name)));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
