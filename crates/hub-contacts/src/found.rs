//! Pictures of contacts that the assistant finds on the web.
//!
//! A wrong face is worse than none. So the page has to name the contact, the picture has to be on that page, and only one
//! person can be in it. Whether it is the right one of all who have this name is for the assistant to find out, and to ask
//! about if it is not sure.

use std::sync::Arc;

use hub_home::{Asking, Entry};
use hub_internet::{
    Problem, WebPage,
    reqwest::{
        Url,
        header::{ACCEPT, HeaderMap, HeaderValue},
    },
};
use hub_protocol::contacts::{ContactPicture, PictureFrom};
use hub_vision::find_faces;
use serde::Deserialize;
use uuid::Uuid;

use crate::{Contacts, ContactsError, NewPicture, Result, pictures::words};

/// Larger ones are no portraits.
const MOST: usize = 25 * 1024 * 1024;
/// A face that is narrower than this many pixels is a blur in the app.
const NARROWEST: f32 = 40.;
/// How many pictures of a page the assistant hears about at once.
const OFFERED: usize = 20;

/// What the assistant has found.
#[derive(Deserialize)]
pub struct Found {
    page: String,
    /// Which one of the pictures on the page, or else the one that stands for the page.
    #[serde(default)]
    picture: Option<String>,
    /// What the page calls them, if that is not the name of the contact.
    #[serde(default)]
    called: Option<String>,
}

fn is_named(page: &WebPage, name: &str) -> bool {
    let (name, there) = (words(name), words(&format!("{} {}", page.title, page.text)));
    !name.is_empty() && name.iter().all(|word| there.binary_search(word).is_ok())
}

/// The address of a picture on a page, which can be a part of one as it is written there.
fn on_page(page: &WebPage, picture: Option<&str>) -> Result<String, String> {
    let wanted = match picture {
        Some(picture) => Url::parse(&page.address).and_then(|at| at.join(picture)).ok().map(String::from),
        None => page.pictures.first().cloned(),
    };
    wanted.filter(|address| page.pictures.contains(address)).ok_or_else(|| {
        let all: Vec<&str> = page.pictures.iter().take(OFFERED).map(String::as_str).collect();
        match all.is_empty() {
            true => "There are no pictures on this page".to_owned(),
            false => format!("This picture isn't on the page. These are:\n{}", all.join("\n")),
        }
    })
}

impl Contacts {
    /// Shows a contact with a picture from the web, unless there is one that counts more.
    pub async fn find_picture(&self, me: Asking, id: Uuid, found: Found) -> Result<ContactPicture> {
        let refused = |problem: Problem| ContactsError::Refused(problem.to_string());
        let contact = self.one(me, id).await?;
        match self.picture(me, id).await {
            Ok((_, ContactPicture { from: PictureFrom::Chosen | PictureFrom::Elsewhere { .. }, .. })) => {
                let words = format!("{} already has a picture that someone chose. It stays.", contact.name);
                return Err(ContactsError::Refused(words));
            }
            Ok(_) | Err(ContactsError::NotFound) => {}
            Err(error) => return Err(error),
        }
        let page = self.internet.page(&found.page).await.map_err(refused)?;
        let called = found.called.as_deref().unwrap_or(&contact.name);
        if !is_named(&page, called) {
            return Err(ContactsError::Refused(format!("This page doesn't mention {called}")));
        }
        let address = on_page(&page, found.picture.as_deref()).map_err(ContactsError::Refused)?;
        let kinds = HeaderMap::from_iter([(ACCEPT, HeaderValue::from_static("image/*"))]);
        let response = self.internet.get(&address, kinds).await.map_err(refused)?;
        let (host, content) = (
            response.url().host_str().unwrap_or_default().to_owned(),
            hub_internet::read(response, MOST).await.map_err(refused)?,
        );
        let entry = Entry::assistant("contact-pictures", format!("Got a picture of {}", contact.name))
            .sent(host, "Requests for the page and the picture on it");
        self.journal.add(self.private.owner(contact.audience, me.user, me.person)?, entry);
        let from = PictureFrom::Page { address: page.address };
        let content = portrait(content).await?;
        self.keep_picture(me, &contact, NewPicture { content, from }).await?;
        Ok(self.picture(me, id).await?.1)
    }
}

/// The one person in a picture.
async fn portrait(content: Vec<u8>) -> Result<Vec<u8>> {
    let refused = |words: &str| ContactsError::Refused(words.to_owned());
    let open = move || hub_media::open(&content).ok().map(|picture| (Arc::new(picture.to_rgb8()), picture));
    let opened = tokio::task::spawn_blocking(open).await.ok().flatten();
    let (small, picture) = opened.ok_or_else(|| refused("There's no picture at this address"))?;
    let faces = find_faces(small).await.map_err(|error| ContactsError::Refused(error.to_string()))?;
    let face = match faces[..] {
        [face] => face,
        [] => return Err(refused("There's no face in this picture")),
        _ => return Err(refused("There's more than one person in this picture. Use one where they're alone.")),
    };
    if face.width * (picture.width() as f32) < NARROWEST {
        return Err(refused("This picture is too small"));
    }
    let cut = move || hub_media::face_at(&picture, [face.x, face.y, face.width, face.height]);
    let cut = tokio::task::spawn_blocking(cut).await.ok().and_then(Result::ok);
    cut.ok_or_else(|| refused("This picture can't be used"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_has_to_be_on_a_page_about_them() {
        let page = WebPage {
            address: "https://clinic.example/team/".into(),
            title: "Our team".into(),
            text: "**Holm, Kari** is a dentist. Per Berg helps her.".into(),
            pictures: vec!["https://clinic.example/team.jpg".into(), "https://clinic.example/team/kari.jpg".into()],
        };
        assert!(is_named(&page, "Kari Holm") && !is_named(&page, "Kari Lund") && !is_named(&page, ""));
        assert_eq!(on_page(&page, None).unwrap(), "https://clinic.example/team.jpg");
        assert_eq!(on_page(&page, Some("kari.jpg")).unwrap(), "https://clinic.example/team/kari.jpg");
        let problem = on_page(&page, Some("https://elsewhere.example/kari.jpg")).unwrap_err();
        assert!(problem.ends_with("https://clinic.example/team/kari.jpg"), "{problem}");
    }
}
