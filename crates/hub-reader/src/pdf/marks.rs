//! What a PDF says about its pictures for people who cannot see them.

use std::collections::HashMap;

use hayro::hayro_syntax::{
    Pdf,
    object::{Array, Dict, Name, Object, ObjectIdentifier, String as Text},
};

/// A tree that is deeper, or larger, is a trap.
const DEEPEST: usize = 64;
const LARGEST: usize = 200_000;

/// Descriptions of figures, by the page and the number of the marked part of it.
#[derive(Default)]
pub struct Marks(HashMap<(ObjectIdentifier, i32), String>);

impl Marks {
    pub fn of(pdf: &Pdf) -> Self {
        let mut marks = Self::default();
        let xref = pdf.xref();
        let root = xref.get::<Dict<'_>>(xref.root_id()).and_then(|root| root.get::<Dict<'_>>("StructTreeRoot"));
        if let Some(kids) = root.and_then(|root| root.get::<Object<'_>>("K")) {
            let mut left = LARGEST;
            marks.walk(&kids, None, None, 0, &mut left);
        }
        marks
    }

    pub fn about(&self, page: Option<ObjectIdentifier>, mark: i32) -> Option<&str> {
        self.0.get(&(page?, mark)).map(String::as_str)
    }

    fn walk(
        &mut self,
        node: &Object<'_>,
        page: Option<ObjectIdentifier>,
        about: Option<&str>,
        depth: usize,
        left: &mut usize,
    ) {
        if depth > DEEPEST || *left == 0 {
            return;
        }
        *left -= 1;
        match node {
            Object::Array(all) => {
                for one in all.iter::<Object<'_>>() {
                    self.walk(&one, page, about, depth + 1, left);
                }
            }
            Object::Number(number) => {
                if let (Some(page), Some(about)) = (page, about) {
                    self.0.insert((page, number.as_i64() as i32), about.to_owned());
                }
            }
            Object::Dict(element) => {
                let page = element.get_ref("Pg").map(Into::into).or(page);
                if let Some(mark) = element.get::<i32>("MCID") {
                    if let (Some(page), Some(about)) = (page, about) {
                        self.0.insert((page, mark), about.to_owned());
                    }
                    return;
                }
                let is_figure = element.get::<Name<'_>>("S").is_some_and(|kind| kind.as_ref() == b"Figure");
                let here = element.get::<Text<'_>>("Alt").filter(|_| is_figure).map(|text| plain(text.as_bytes()));
                let about = here.as_deref().map(str::trim).filter(|about| !about.is_empty()).or(about);
                if let Some(kids) = element.get::<Object<'_>>("K") {
                    self.walk(&kids, page, about, depth + 1, left);
                }
            }
            _ => {}
        }
    }
}

/// Text outside of pages has three ways to be written.
pub fn plain(text: &[u8]) -> String {
    match text {
        [0xfe, 0xff, rest @ ..] => {
            let units: Vec<u16> = rest.chunks_exact(2).map(|pair| u16::from_be_bytes([pair[0], pair[1]])).collect();
            String::from_utf16_lossy(&units)
        }
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        // Its own set of letters is that of Western Europe, but for a few signs.
        _ => match str::from_utf8(text) {
            Ok(text) => text.into(),
            Err(_) => text.iter().map(|&byte| char::from(byte)).collect(),
        },
    }
}

/// Headings by the page each begins on.
pub type Headings = HashMap<ObjectIdentifier, String>;

/// Those that a PDF lists for finding one's way.
pub fn headings(pdf: &Pdf) -> Headings {
    let mut found = Headings::new();
    let xref = pdf.xref();
    let Some(root) = xref.get::<Dict<'_>>(xref.root_id()) else { return found };
    let mut left = LARGEST;
    let mut next: Vec<Dict<'_>> =
        root.get::<Dict<'_>>("Outlines").and_then(|all| all.get("First")).into_iter().collect();
    while let Some(heading) = next.pop() {
        left -= 1;
        if left == 0 {
            break;
        }
        next.extend(heading.get("Next"));
        next.extend(heading.get("First"));
        let action = || heading.get::<Dict<'_>>("A").and_then(|action| action.get::<Object<'_>>("D"));
        let mut target = heading.get::<Object<'_>>("Dest").or_else(action);
        if let Some(name) = target.as_ref().and_then(name_of) {
            target = named(&root, &name);
        }
        let place = match target {
            Some(Object::Array(place)) => Some(place),
            Some(Object::Dict(target)) => target.get::<Array<'_>>("D"),
            _ => None,
        };
        let page = place.and_then(|place| place.raw_iter().next()).and_then(|page| page.as_obj_ref());
        if let (Some(page), Some(title)) = (page, heading.get::<Text<'_>>("Title")) {
            let title = plain(title.as_bytes()).split_whitespace().collect::<Vec<_>>().join(" ");
            // What begins first on a page comes first.
            if !title.is_empty() {
                found.entry(page.into()).or_insert(title);
            }
        }
    }
    found
}

fn name_of(target: &Object<'_>) -> Option<Vec<u8>> {
    match target {
        Object::Name(name) => Some(name.as_ref().to_vec()),
        Object::String(name) => Some(name.as_bytes().to_vec()),
        _ => None,
    }
}

/// What a name in the document stands for.
fn named<'a>(root: &Dict<'a>, name: &[u8]) -> Option<Object<'a>> {
    if let Some(all) = root.get::<Dict<'_>>("Dests") {
        return all.get(name);
    }
    let tree = root.get::<Dict<'_>>("Names")?.get::<Dict<'_>>("Dests")?;
    let mut found = None;
    super::files::leaves(&tree, &mut |key, target| {
        if found.is_none() && key == name {
            found = Some(target);
        }
    });
    found
}
