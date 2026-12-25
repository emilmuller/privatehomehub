//! The assistant's browser, live: a stream of pictures and news that stays open for as long as somebody looks on.

use serde::{Deserialize, Serialize};

/// Something new about the page that is open.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "news", rename_all = "snake_case")]
pub enum BrowserNews {
    /// How large the page is. Pictures can have more pixels.
    Size { width: u32, height: u32 },
    /// Another one is open now.
    Page { address: String, title: String },
    /// The assistant is about to press here, in the measures of the page.
    Pointer { x: f32, y: f32 },
    /// Nobody else sees the page now, because someone enters what only they should know. Pictures come again after it.
    Private,
    /// The browser is closed, and nothing comes any more.
    Gone,
    /// From a newer hub.
    #[serde(other)]
    Unknown,
}

/// One piece of the stream.
#[derive(Debug, Clone, PartialEq)]
pub enum Glimpse {
    /// All of the page, as a JPEG or a PNG.
    Picture(Vec<u8>),
    News(BrowserNews),
}

const PICTURE: u8 = 1;
const NEWS: u8 = 2;
/// What it is, and how long.
const HEAD: usize = 5;
/// No picture of a page is larger.
const LARGEST: usize = 32 << 20;

/// The way a picture goes over the network.
pub fn pack_picture(picture: &[u8]) -> Vec<u8> {
    pack(PICTURE, picture)
}

pub fn pack_news(news: &BrowserNews) -> Vec<u8> {
    pack(NEWS, &serde_json::to_vec(news).unwrap_or_default())
}

fn pack(what: u8, content: &[u8]) -> Vec<u8> {
    let length = u32::try_from(content.len()).unwrap_or(u32::MAX);
    let mut packed = Vec::with_capacity(HEAD + content.len());
    packed.push(what);
    packed.extend(length.to_be_bytes());
    packed.extend(content);
    packed
}

/// Puts the stream together again, which arrives in pieces of any size.
#[derive(Default)]
pub struct Unpack(Vec<u8>);

impl Unpack {
    pub fn push(&mut self, bytes: &[u8]) {
        self.0.extend(bytes);
    }

    /// The next one that is there completely.
    pub fn take(&mut self) -> Option<Glimpse> {
        loop {
            let [what, length @ ..] = *self.0.first_chunk::<HEAD>()?;
            let end = HEAD + u32::from_be_bytes(length) as usize;
            if end > LARGEST {
                // This is no stream of ours.
                self.0.clear();
                return None;
            }
            if self.0.len() < end {
                return None;
            }
            let content: Vec<u8> = self.0.drain(..end).skip(HEAD).collect();
            match what {
                PICTURE => return Some(Glimpse::Picture(content)),
                NEWS => return Some(Glimpse::News(serde_json::from_slice(&content).unwrap_or(BrowserNews::Unknown))),
                // From a newer hub.
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_does_not_matter_in_which_pieces_it_arrives() {
        let page = BrowserNews::Page { address: "https://a.example".into(), title: "Å".into() };
        let sent = [pack_news(&page), pack_picture(&[7; 300]), pack(9, b"new"), pack_news(&BrowserNews::Gone)].concat();
        for size in [1, 2, 7, 1000] {
            let mut unpack = Unpack::default();
            let mut got = Vec::new();
            for piece in sent.chunks(size) {
                unpack.push(piece);
                got.extend(std::iter::from_fn(|| unpack.take()));
            }
            let all = [Glimpse::News(page.clone()), Glimpse::Picture(vec![7; 300]), Glimpse::News(BrowserNews::Gone)];
            assert_eq!(got, all);
        }
    }

    #[test]
    fn what_is_no_stream_of_a_browser_is_ignored() {
        let mut unpack = Unpack::default();
        unpack.push(b"<html>not found</html>");
        assert_eq!(unpack.take(), None);
        unpack.push(&pack_news(&BrowserNews::Private));
        assert_eq!(unpack.take(), Some(Glimpse::News(BrowserNews::Private)));
    }
}
