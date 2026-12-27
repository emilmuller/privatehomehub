//! The assistant's browser, live: a stream of pictures and news that stays open for as long as somebody looks on, and what
//! people do there with their own hands.

use serde::{Deserialize, Serialize};

use crate::Bytes;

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
    /// How far somebody is with signing in here.
    SignIn { is: SignInState },
    /// The website asks for a passkey, which only the device in front of them can get. The answer is [`Hand::Passkey`].
    Passkey { ask: PasskeyAsk },
    /// This page is closed or no longer in front, and nothing comes any more. Another one may be open already.
    Gone,
    /// From a newer hub.
    #[serde(other)]
    Unknown,
}

/// How far a sign-in is. The hub does the steps that it knows from the last time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignInState {
    /// They do it all themselves.
    #[default]
    ByHand,
    /// The hub does the next steps.
    Goes,
    /// They have to go on, usually because only they know what to enter.
    Theirs,
    /// The page waits for something that isn't on it, such as an approval on a phone.
    Waits,
    /// They are signed in, and the page is about to close.
    Done,
}

/// A question for whoever keeps the passkeys of somebody.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasskeyAsk {
    pub id: u64,
    /// The website that the passkey is for, such as `example.com`.
    pub rp_id: String,
    /// What the passkey signs, as JSON.
    pub client_data: String,
    /// Only one of these. If there are none, the person picks from all they have there.
    #[serde(default)]
    pub only: Vec<Bytes>,
    #[serde(default)]
    pub verifies: Verifies,
}

/// Whether they have to show that it is them, such as with their finger.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verifies {
    Required,
    Discouraged,
    #[default]
    #[serde(other)]
    Preferred,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasskeyAnswer {
    pub credential_id: Bytes,
    /// Whose it is, if the passkey says so.
    #[serde(default)]
    pub user: Option<Bytes>,
    pub authenticator_data: Bytes,
    pub signature: Bytes,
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

/// What somebody does on the page. Places are in pixels of the page. Apps send several together and wait for the hub before
/// they send more, so that everything happens in the order in which it was done.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Hand {
    /// The pointer is there now.
    Point {
        at: (f32, f32),
        /// With the button of the mouse held down.
        #[serde(default)]
        drags: bool,
    },
    Press {
        at: (f32, f32),
        is_down: bool,
        /// 2 for the second press of a double click.
        times: u8,
    },
    Scroll {
        at: (f32, f32),
        by: (f32, f32),
    },
    Key {
        /// As browsers call it, such as `Enter` or `a`.
        key: String,
        /// What it writes, if it writes something.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default)]
        held: Held,
        is_down: bool,
    },
    /// Puts a text where the person writes, such as one that they paste.
    Write {
        text: String,
    },
    Open {
        address: String,
    },
    /// The page is shown in a window of this size now.
    Resize {
        width: u32,
        height: u32,
    },
    Back,
    Reload,
    /// The answer to [`BrowserNews::Passkey`]. None if they don't want to, or have none.
    Passkey {
        id: u64,
        answer: Option<PasskeyAnswer>,
    },
}

/// Keys that are held down while another one is pressed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Held {
    pub alt: bool,
    pub control: bool,
    pub command: bool,
    pub shift: bool,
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
        unpack.push(&pack_news(&BrowserNews::Gone));
        assert_eq!(unpack.take(), Some(Glimpse::News(BrowserNews::Gone)));
    }
}
