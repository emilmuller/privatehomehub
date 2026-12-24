//! Files that are attached to a PDF, such as the numbers of an invoice for the computer of whoever pays it.

use hayro::hayro_syntax::{
    Pdf,
    object::{Array, Dict, Name, Object, Stream, String as Text},
};

use super::marks::plain;

const DEEPEST: usize = 32;
const MOST: usize = 10_000;

pub struct Attached {
    pub name: String,
    pub about: String,
    /// Where a pin with it is on a page. Most belong to the whole document.
    pub page: Option<u32>,
    pub content: Vec<u8>,
}

pub fn attached(pdf: &Pdf) -> Vec<Attached> {
    let xref = pdf.xref();
    let mut all = Vec::new();
    if let Some(root) = xref.get::<Dict<'_>>(xref.root_id()) {
        let tree = root.get::<Dict<'_>>("Names").and_then(|names| names.get::<Dict<'_>>("EmbeddedFiles"));
        if let Some(tree) = tree {
            leaves(&tree, &mut |key, file| {
                if let Object::Dict(file) = file {
                    all.extend(open(&file, Some(&plain(key)), None));
                }
            });
        }
        for file in root.get::<Array<'_>>("AF").into_iter().flat_map(|files| files.iter::<Dict<'_>>()) {
            all.extend(open(&file, None, None));
        }
    }
    for (number, page) in (1..).zip(pdf.pages().iter()) {
        for note in page.raw().get::<Array<'_>>("Annots").into_iter().flat_map(|notes| notes.iter::<Dict<'_>>()) {
            if note.get::<Name<'_>>("Subtype").is_some_and(|kind| kind.as_ref() == b"FileAttachment")
                && let Some(file) = note.get::<Dict<'_>>("FS")
            {
                all.extend(open(&file, None, Some(number)));
            }
        }
    }
    all
}

fn open(file: &Dict<'_>, key: Option<&str>, page: Option<u32>) -> Option<Attached> {
    let text = |key: &str| file.get::<Text<'_>>(key).map(|text| plain(text.as_bytes())).filter(|text| !text.is_empty());
    let content = file.get::<Dict<'_>>("EF")?;
    let content = content.get::<Stream<'_>>("UF").or_else(|| content.get::<Stream<'_>>("F"))?;
    // They may be written with the folders of whoever attached them.
    let name = text("UF").or_else(|| text("F")).or(key.map(str::to_owned)).unwrap_or("Attachment".into());
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default().to_owned();
    Some(Attached {
        name,
        about: text("Desc").unwrap_or_default(),
        page,
        content: content.decoded().ok()?.into_owned(),
    })
}

/// Everything in a tree that is sorted by name.
pub fn leaves<'a>(tree: &Dict<'a>, found: &mut impl FnMut(&[u8], Object<'a>)) {
    let (mut next, mut left) = (vec![(tree.clone(), 0)], MOST);
    while let Some((node, depth)) = next.pop() {
        if let Some(names) = node.get::<Array<'_>>("Names") {
            let mut names = names.iter::<Object<'_>>();
            while let (Some(key), Some(value)) = (names.next(), names.next()) {
                if left == 0 {
                    return;
                }
                left -= 1;
                if let Object::String(key) = key {
                    found(key.as_bytes(), value);
                }
            }
        }
        if depth < DEEPEST {
            let kids = node.get::<Array<'_>>("Kids");
            next.extend(kids.into_iter().flat_map(|kids| kids.iter::<Dict<'_>>()).map(|kid| (kid, depth + 1)));
        }
    }
}
