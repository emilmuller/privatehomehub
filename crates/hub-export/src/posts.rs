//! The posts and the notes on the wall, each as a text with its photos and with what others said about it.

use std::{collections::HashMap, path::Path};

use hub_client::{
    Error,
    protocol::{
        History, Note, Post,
        data::{FileCopy, FilesCopy, POSTS},
    },
};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use uuid::Uuid;

use crate::{
    Export, Part, json,
    names::Names,
    texts::{day, moment},
};

const IN_A_LINK: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~').remove(b'/');

/// Words of a post in the name of its file.
const LONGEST_NAME: usize = 6;

impl Export<'_> {
    /// Those of this person, or of everyone at home. What people in other homes wrote belongs to them. They go into the
    /// folder `name`, and photos that are only here because of a post are added to `files`.
    pub async fn posts(&mut self, to: &Path, name: &str, exact: &Path, files: &mut FilesCopy) -> Result<(), Error> {
        let mut posts = self.session.all_posts().await?;
        posts.extend(self.session.notes().await?.notes);
        posts.extend(self.session.removed_notes().await?);
        posts.retain(|post| post.author.home.is_none() && (post.is_mine || self.wanted.shared));
        let mut places: HashMap<Uuid, String> = files.files.iter().map(|file| (file.id, file.path.clone())).collect();
        let mut names = Names::default();
        for (done, post) in posts.iter().enumerate() {
            self.tell(Part::Posts, done, posts.len());
            for photo in post.photos.iter().filter(|photo| !places.contains_key(&photo.id)).collect::<Vec<_>>() {
                match self.photo(photo.id, to, name, &mut names).await {
                    Ok(copy) => {
                        places.insert(photo.id, copy.path.clone());
                        files.files.push(copy);
                    }
                    Err(error) => self.leave_out(format!("A photo in the post of {}", moment(post.at)), error)?,
                }
            }
            let photos = post.photos.iter().filter_map(|photo| places.get(&photo.id));
            let text = markdown(post, photos.map(|place| format!("../{place}")));
            self.write(to.join(name).join(names.file(&format!("{} {}.md", day(post.at), title(post)))), text).await?;
        }
        if !posts.is_empty() {
            self.write(exact.join(POSTS), json(&posts)?).await?;
        }
        Ok(())
    }

    async fn photo(&mut self, id: Uuid, to: &Path, folder: &str, names: &mut Names) -> Result<FileCopy, Error> {
        let photo = self.session.file(id).await?;
        let path = format!("{folder}/{}", names.file(&photo.name));
        tokio::fs::create_dir_all(to.join(folder)).await.map_err(crate::disk)?;
        self.session.download(id, &to.join(&path)).await?;
        self.outcome.files += 1;
        let photo =
            History { taken_at: Some(photo.taken_at), place: photo.place, is_complete: true, ..History::default() };
        Ok(FileCopy { id, path, photo: Some(photo) })
    }
}

/// The first words, or who posted it if there are none.
fn title(post: &Post) -> String {
    let words: Vec<&str> = post.text.split_whitespace().take(LONGEST_NAME).collect();
    if words.is_empty() { post.author.name.clone() } else { words.join(" ") }
}

fn markdown(post: &Post, photos: impl Iterator<Item = String>) -> String {
    let mut text = format!("**{}**, {}\n", post.author.name, moment(post.at));
    match &post.note {
        Some(Note { removed_at: Some(at), .. }) => text += &format!("\nNote, removed from the wall {}\n", moment(*at)),
        Some(_) => text += "\nNote on the wall\n",
        None => {}
    }
    if !post.text.is_empty() {
        text += &format!("\n{}\n", post.text);
    }
    for photo in photos {
        text += &format!("\n![]({})\n", utf8_percent_encode(&photo, IN_A_LINK));
    }
    if !post.talk.hearts.is_empty() {
        let hearts: Vec<&str> = post.talk.hearts.iter().map(|who| who.name.as_str()).collect();
        text += &format!("\nHearts: {}\n", hearts.join(", "));
    }
    if !post.talk.comments.is_empty() {
        text += "\n## Comments\n";
    }
    for said in &post.talk.comments {
        text += &format!("\n**{}**, {}\n\n{}\n", said.author.name, moment(said.at), said.text);
    }
    text
}
