//! E-books: an archive with a page of the web for each chapter.

use std::collections::HashMap;

use crate::{
    enclosed::{Found, Take},
    flow::Flow,
    office::{Archive, beside, parse},
    web,
};

pub struct Book<'a> {
    archive: Archive<'a>,
    /// In the order in which they are read.
    chapters: Vec<String>,
    cover: Option<String>,
}

impl<'a> Book<'a> {
    pub fn open(bytes: &'a [u8]) -> Option<Self> {
        let mut archive = Archive::open(bytes)?;
        let container = archive.text("META-INF/container.xml")?;
        let container = parse(&container)?;
        let list = container.descendants().find(|node| node.tag_name().name() == "rootfile")?.attribute("full-path")?;
        let package = archive.text(list)?;
        let package = parse(&package)?;
        let all = |name: &'static str| package.descendants().filter(move |node| node.tag_name().name() == name);
        let mut parts: HashMap<&str, String> = HashMap::new();
        let mut cover =
            all("meta").find(|meta| meta.attribute("name") == Some("cover")).and_then(|it| it.attribute("content"));
        for item in all("item") {
            if let (Some(id), Some(place)) = (item.attribute("id"), item.attribute("href")) {
                parts.insert(id, beside(list, place));
                if item.attribute("properties").is_some_and(|all| all.split(' ').any(|one| one == "cover-image")) {
                    cover = Some(id);
                }
            }
        }
        let chapters = all("itemref").filter_map(|item| parts.get(item.attribute("idref")?).cloned()).collect();
        let cover = cover.and_then(|id| parts.get(id).cloned());
        Some(Self { archive, chapters, cover })
    }

    /// The chapters with where each is in the archive. One that is damaged is empty, so that the others keep their number.
    pub fn chapters(&mut self) -> Vec<(String, Flow)> {
        let chapters = std::mem::take(&mut self.chapters);
        let open = |place: String| {
            let flow = self.archive.text(&place).and_then(|page| web::flow(&page)).unwrap_or_default();
            (place, flow)
        };
        chapters.into_iter().map(open).collect()
    }
}

pub fn take(bytes: &[u8], taker: &mut impl Take) -> Option<()> {
    let mut book = Book::open(bytes)?;
    if let Some(cover) = book.cover.take().and_then(|cover| book.archive.bytes(&cover)) {
        let found = Found { name: Some("Cover".into()), page: Some(1), ..Found::default() };
        taker.take_picture(cover, found);
    }
    for (number, (place, flow)) in (1..).zip(book.chapters()) {
        let mut open = |at: &str| web::inline(at).or_else(|| book.archive.bytes(&beside(&place, at)));
        flow.take(Some(number), None, &mut open, taker);
    }
    Some(())
}
