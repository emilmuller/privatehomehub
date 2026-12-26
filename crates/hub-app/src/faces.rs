//! Keeps the pictures of people as they are on the hub.
//!
//! The pictures of the people who use this computer are also in a folder, so that the page to sign in can show them.
//! Those of everybody else, also of people in other homes, are only in memory, and go when whoever is signed in leaves.
//!
//! There can be thousands of contacts and of companies that wrote an email. Their pictures only come once somebody would see
//! them.

use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::PathBuf,
    time::Duration,
};

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Global};
use hub_client::{
    Error,
    protocol::{
        HubKey, PersonPicture,
        contacts::{CONTACTS, ContactPicture, PICTURES, PictureFrom},
        homes::{HOMES, Homes},
    },
};
use hub_ui::{Face, Faces, Wanted};
use uuid::Uuid;

use crate::{Account, Loaded, folder, online};

/// How long to wait before asking again for a picture that did not arrive because the hub was away.
const PATIENCE: Duration = Duration::from_secs(30);

/// The pictures on the hub of whoever is signed in.
struct Looks {
    pictures: Loaded<Vec<PersonPicture>>,
    /// With the people of other homes, whom the hub knows by ids of its own.
    homes: Loaded<Homes>,
    /// Which version of whose picture is shown, or on its way.
    shown: HashMap<Uuid, String>,
    contacts: Loaded<Vec<ContactPicture>>,
    /// Which contacts have a picture, and which one was shown last.
    known: HashMap<Uuid, String>,
}

/// Lasts as long as somebody is signed in.
struct TheLooks(Entity<Looks>);

impl Global for TheLooks {}

/// Shows the people who use this computer, before anybody has signed in.
pub(crate) fn init(cx: &mut App) {
    let read = cx.background_executor().spawn(async {
        let read = |(person, file): (Uuid, PathBuf)| Some((person, Face::new(&fs::read(file).ok()?).ok()?));
        on_this_computer().into_iter().filter_map(read).collect::<Vec<_>>()
    });
    cx.spawn(async move |cx| {
        let faces = read.await;
        cx.update(|cx| {
            for (person, face) in faces {
                // Whoever signed in this quickly has a newer one.
                if !Faces::knows(person, cx) {
                    Faces::set(person, Some(face), cx);
                }
            }
        });
    })
    .detach();
}

pub(crate) fn follow(cx: &mut App) {
    let looks = cx.new(|cx: &mut Context<Looks>| {
        Loaded::follow(
            cx,
            &["pictures"],
            |this: &mut Looks| &mut this.pictures,
            |session| async move { session.pictures().await },
        );
        Loaded::follow(
            cx,
            &[HOMES],
            |this: &mut Looks| &mut this.homes,
            |session| async move { session.homes().await },
        );
        // Somebody may have a contact who has chosen another picture in a connected home.
        Loaded::follow(
            cx,
            &[PICTURES, CONTACTS, HOMES],
            |this: &mut Looks| &mut this.contacts,
            |session| async move { session.contact_pictures().await },
        );
        cx.observe_self(|this, cx| {
            this.show(cx);
            this.show_contacts(cx);
        })
        .detach();
        Looks {
            pictures: Loaded::Loading,
            homes: Loaded::Loading,
            shown: HashMap::new(),
            contacts: Loaded::Loading,
            known: HashMap::new(),
        }
    });
    let get = looks.downgrade();
    Faces::get_with(
        move |wanted, cx| {
            let _ = get.update(cx, |looks, cx| looks.get(wanted, cx));
        },
        cx,
    );
    cx.set_global(TheLooks(looks));
}

/// Where the picture of a contact is from, if it has one.
pub fn picture_of_contact(contact: Uuid, cx: &App) -> Option<ContactPicture> {
    let looks = cx.try_global::<TheLooks>()?.0.read(cx);
    looks.contacts.ready()?.iter().find(|picture| picture.contact == contact).cloned()
}

pub(crate) fn forget(cx: &mut App) {
    if cx.has_global::<TheLooks>() {
        cx.remove_global::<TheLooks>();
    }
    Faces::get_no_more(cx);
    let stay: HashSet<Uuid> = on_this_computer().into_iter().map(|(person, _)| person).collect();
    for person in Faces::people(cx) {
        if !stay.contains(&person) {
            Faces::set(person, None, cx);
        }
    }
}

/// Somebody does not use this computer any more.
pub fn forget_face(hub: HubKey, person: Uuid, cx: &mut App) {
    delete(hub, person);
    Faces::set(person, None, cx);
}

impl Looks {
    /// Contacts can have other pictures than before. Those that are on the screen change right away.
    fn show_contacts(&mut self, cx: &mut Context<Self>) {
        let Some(pictures) = self.contacts.ready() else { return };
        let now: HashMap<Uuid, String> =
            pictures.iter().map(|picture| (picture.contact, picture.version.clone())).collect();
        if now == self.known {
            return;
        }
        let before = std::mem::replace(&mut self.known, now);
        for contact in before.keys().filter(|contact| !self.known.contains_key(contact)) {
            Faces::set(*contact, None, cx);
        }
        let new = self.known.iter().filter(|(contact, version)| before.get(contact) != Some(version));
        let (there, others): (Vec<Uuid>, Vec<Uuid>) =
            new.map(|(contact, _)| *contact).partition(|contact| Faces::knows(*contact, cx));
        Faces::ask_again(others.into_iter().chain(before.into_keys()).map(Wanted::Face), cx);
        there.into_iter().for_each(|contact| self.get(Wanted::Face(contact), cx));
    }

    fn get(&mut self, wanted: Wanted, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let (id, is_logo) = match wanted {
            Wanted::Logo(logo) => (logo, true),
            Wanted::Face(contact) => {
                let pictures = self.contacts.ready().map(Vec::as_slice).unwrap_or_default();
                let Some(picture) = pictures.iter().find(|picture| picture.contact == contact) else { return };
                (contact, matches!(picture.from, PictureFrom::Logo { .. }))
            }
        };
        let version = self.known.get(&id).cloned();
        let answer = online(cx, async move {
            let picture = match wanted {
                Wanted::Logo(logo) => session.mail_logo(logo).await?,
                Wanted::Face(contact) => session.contact_picture(contact).await?,
            };
            let read = move || if is_logo { Face::logo(&picture) } else { Face::small(&picture) };
            let face = tokio::task::spawn_blocking(read).await.expect("reading a picture does not panic");
            Ok::<_, Error>(face.map_err(io::Error::other)?)
        });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            if matches!(answer, Err(Error::Unreachable)) {
                cx.background_executor().timer(PATIENCE).await;
                return this.update(cx, |_, cx| Faces::ask_again([wanted], cx));
            }
            this.update(cx, |this: &mut Self, cx| match answer {
                // There may be yet another one in the meantime.
                Ok(face) if this.known.get(&id) == version.as_ref() => Faces::set(id, Some(face), cx),
                Ok(_) => {}
                Err(error) => tracing::debug!(%error, "a picture did not arrive"),
            })
        })
        .detach();
    }

    fn show(&mut self, cx: &mut Context<Self>) {
        let Some(pictures) = self.pictures.ready().cloned() else { return };
        let Account { session, me } = cx.global::<Account>().clone();
        let hub = session.hub().key();

        let homes = self.homes.ready().map(|homes| homes.homes.as_slice()).unwrap_or_default();
        let elsewhere = homes
            .iter()
            .flat_map(|home| &home.people)
            .filter_map(|person| Some((PersonPicture { person: person.id, version: person.picture.clone()? }, true)));
        let pictures: Vec<_> = pictures.into_iter().map(|picture| (picture, false)).chain(elsewhere).collect();
        let have: HashSet<Uuid> = pictures.iter().map(|(picture, _)| picture.person).collect();
        let kept = on_this_computer().into_iter().filter(|(person, _)| file(hub, *person).is_some_and(|f| f.exists()));
        let known: HashSet<Uuid> = kept.map(|(person, _)| person).chain(self.shown.keys().copied()).collect();
        for person in known.difference(&have) {
            self.shown.remove(person);
            delete(hub, *person);
            Faces::set(*person, None, cx);
        }

        for (PersonPicture { person, version }, is_elsewhere) in pictures {
            if self.shown.get(&person) == Some(&version) {
                continue;
            }
            self.shown.insert(person, version.clone());
            let session = session.clone();
            let keep = file(hub, person).filter(|file| person == me.person.id || file.exists());
            let answer = online(cx, async move {
                let picture = match is_elsewhere {
                    true => session.picture_elsewhere(person).await?,
                    false => session.picture(person).await?,
                };
                let read = move || {
                    let face = Face::new(&picture).map_err(io::Error::other)?;
                    if let Some(file) = keep
                        && let Err(error) = write(&file, &picture)
                    {
                        tracing::warn!(%error, "a picture could not be kept for the page to sign in");
                    }
                    Ok::<_, io::Error>(face)
                };
                Ok::<_, Error>(tokio::task::spawn_blocking(read).await.expect("reading a picture does not panic")?)
            });
            cx.spawn(async move |this, cx| {
                let answer = answer.await;
                this.update(cx, |this: &mut Self, cx| {
                    // They may have chosen yet another one in the meantime.
                    if this.shown.get(&person) != Some(&version) {
                        return;
                    }
                    match answer {
                        Ok(face) => Faces::set(person, Some(face), cx),
                        Err(error) => {
                            tracing::debug!(%error, "a picture did not arrive");
                            this.shown.remove(&person);
                        }
                    }
                })
            })
            .detach();
        }
    }
}

/// Where the picture of somebody who uses this computer is kept.
fn file(hub: HubKey, person: Uuid) -> Option<PathBuf> {
    Some(folder()?.join("faces").join(hub.to_string()).join(format!("{person}.jpg")))
}

fn on_this_computer() -> Vec<(Uuid, PathBuf)> {
    let inside = |folder: PathBuf| fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path());
    let hubs = folder().into_iter().flat_map(|folder| inside(folder.join("faces")));
    hubs.flat_map(inside).filter_map(|file| Some((file.file_stem()?.to_str()?.parse().ok()?, file))).collect()
}

fn write(file: &PathBuf, picture: &[u8]) -> io::Result<()> {
    fs::create_dir_all(file.parent().unwrap_or(file))?;
    let new = file.with_extension("new");
    fs::write(&new, picture)?;
    fs::rename(new, file)
}

fn delete(hub: HubKey, person: Uuid) {
    if let Some(file) = file(hub, person)
        && let Err(error) = fs::remove_file(file)
        && error.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(%error, "a picture could not be deleted");
    }
}
