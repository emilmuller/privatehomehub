//! Draws pages that somebody else designed, such as those in emails, without a browser.
//!
//! Nothing here trusts what a page says. No script in it runs, and nothing is fetched: whoever shows a page hands over its
//! pictures, which it knows as `picture:0`, `picture:1` and so on. Each page has a thread of its own, so one that is too much
//! for it takes nothing else with it, and nobody who types or scrolls ever waits for it. Only in a browser there are no
//! threads.

mod dark;
mod drawing;

use std::{ops::Range, sync::Arc};

use bytes::Bytes;
use futures::{
    FutureExt, StreamExt,
    channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded},
};

use drawing::Drawing;
pub use drawing::{add_fonts, get_ready};

/// Deep pages need a lot of it, and only what is used takes room.
const STACK: usize = 64 << 20;
/// How high each piece of the picture of a page is, in pixels of the screen.
pub const PIECE: u32 = 1024;

/// How a page should look.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    /// How wide it may be, in points.
    pub width: f32,
    /// How many pixels a point has.
    pub scale: f32,
    /// How many times larger than the sender made it, for people who want larger text.
    pub text: f32,
    pub reading: Reading,
    pub paper: Paper,
    /// Without the parts that whoever hands it over has marked with `data-earlier`.
    pub hides_earlier: bool,
}

/// How somebody reads all other text. A page on [`Paper::Clear`] stands among it and is nothing but text, so it looks like
/// that too. A page that somebody designed stays as it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    /// How large the letters are, in points.
    pub size: f32,
    /// How high the small ones among them are, such as an x. Most letters of the page get as high as these, because fonts
    /// look differently large at the same size. All others stay as many times larger or smaller than those.
    pub small: f32,
    /// How long a line may be, in points.
    pub line: f32,
    /// If they chose a font. It is used in place of those that the page asks for.
    pub font: Option<Arc<str>>,
    /// Links that the sender gave no color have this one, in red, green and blue.
    pub link: [u8; 3],
}

/// What a page is drawn on. The colours are red, green and blue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paper {
    White,
    /// A page that was made for white paper looks as if it was made for this.
    Toned([u8; 3]),
    /// It has no paper and no room at its sides, because it stands among other things. They have this colour behind them.
    Clear([u8; 3]),
}

/// A page that is open. It goes when this does.
pub struct Page(UnboundedSender<Ask>);

enum Ask {
    Picture(u32, Option<Bytes>),
    Look(Look),
    Show(Range<f32>),
    Point(f32, f32),
    Press { x: f32, y: f32, clicks: usize },
    Drag(f32, f32),
    SelectAll,
    Clear,
}

/// What a page tells whoever shows it.
#[derive(Debug, Clone, PartialEq)]
pub enum Said {
    /// It is this high now, in points. Every piece that came before this is old.
    Height(f32),
    Piece(Piece),
    /// Nobody has looked at this piece for a while, and it only takes room.
    Gone(u32),
    Over(Over),
    /// What somebody selected.
    Selected(String),
    /// Nobody can draw this.
    Failed,
}

/// What the pointer is over.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Over {
    pub link: Option<Link>,
    /// Something to read, which somebody can select.
    pub is_text: bool,
}

/// A piece of the picture, across its whole width. It takes the place of the one with the same number.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    /// It begins this many times [`PIECE`] below the top.
    pub number: u32,
    pub width: u32,
    pub height: u32,
    /// Blue, green, red and how opaque, for each pixel.
    pub pixels: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub address: String,
    pub words: String,
}

impl Page {
    /// Nothing is drawn before [`Self::look`] and [`Self::show`].
    #[cfg(not(target_family = "wasm"))]
    pub fn open(html: String, say: impl Fn(Said) + Send + 'static) -> Self {
        let (asks, asked) = unbounded();
        let begun = std::thread::Builder::new().name("page".into()).stack_size(STACK).spawn(move || {
            let work = || futures::executor::block_on(run(&html, asked, &say));
            let drawn = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            if !matches!(drawn, Ok(Some(()))) {
                say(Said::Failed);
            }
        });
        if let Err(error) = begun {
            // Whoever shows it sees that nothing comes.
            tracing::error!("There is no thread for a page: {error}");
        }
        Self(asks)
    }

    /// Nothing is drawn before [`Self::look`] and [`Self::show`]. In a browser there is only one thread, so it is drawn
    /// between everything else.
    #[cfg(target_family = "wasm")]
    pub fn open(html: String, say: impl Fn(Said) + 'static) -> Self {
        let (asks, asked) = unbounded();
        hub_tasks::spawn(async move {
            if run(&html, asked, &say).await.is_none() {
                say(Said::Failed);
            }
        });
        Self(asks)
    }

    // It does not listen any more only once it has failed, and has said so.

    /// One of its pictures. None if there is nothing to see.
    pub fn picture(&self, number: u32, content: Option<Vec<u8>>) {
        let _ = self.0.unbounded_send(Ask::Picture(number, content.map(Bytes::from)));
    }

    pub fn look(&self, look: Look) {
        let _ = self.0.unbounded_send(Ask::Look(look));
    }

    /// Somebody sees this part, in points from the top.
    pub fn show(&self, part: Range<f32>) {
        let _ = self.0.unbounded_send(Ask::Show(part));
    }

    /// The pointer moved, in points from the top left.
    pub fn point(&self, x: f32, y: f32) {
        let _ = self.0.unbounded_send(Ask::Point(x, y));
    }

    /// Begins to select. Two clicks select a word, and three everything around it.
    pub fn press(&self, x: f32, y: f32, clicks: usize) {
        let _ = self.0.unbounded_send(Ask::Press { x, y, clicks });
    }

    /// Selects up to there.
    pub fn drag(&self, x: f32, y: f32) {
        let _ = self.0.unbounded_send(Ask::Drag(x, y));
    }

    pub fn select_all(&self) {
        let _ = self.0.unbounded_send(Ask::SelectAll);
    }

    /// Selects nothing any more.
    pub fn clear(&self) {
        let _ = self.0.unbounded_send(Ask::Clear);
    }
}

/// All of a page at once, for whoever does not look at it in a window. `pictures` are the ones it knows by their numbers, and
/// `letters` fonts that it can use. Nothing below `highest` is drawn. Returns the width, the height, and red, green, blue and
/// how opaque for each pixel, or nothing if nobody can draw it.
pub fn whole(
    html: String,
    look: Look,
    pictures: Vec<Vec<u8>>,
    letters: Vec<&'static [u8]>,
    highest: f32,
) -> Option<(u32, u32, Vec<u8>)> {
    with_page(html, look, pictures, letters, move |drawing| drawing.whole(highest))
}

/// The words on it that nobody can read, because there is no room for them or something cuts them off. Those in an element
/// with the attribute `data-apart` do not count, and one with `data-scrolls` hides nothing. Nothing is drawn for this.
pub fn unread(html: String, look: Look, letters: Vec<&'static [u8]>) -> Option<Vec<String>> {
    with_page(html, look, vec![], letters, Drawing::unread)
}

/// Pages can be as deep as they like, so each has a thread with room for that.
fn with_page<T: Send + 'static>(
    html: String,
    look: Look,
    pictures: Vec<Vec<u8>>,
    letters: Vec<&'static [u8]>,
    ask: impl FnOnce(&mut Drawing) -> Option<T> + Send + 'static,
) -> Option<T> {
    let work = move || {
        let mut drawing = Drawing::new(&html, &letters)?;
        for (number, content) in pictures.into_iter().enumerate() {
            drawing.picture(number as u32, Some(content.into()));
        }
        drawing.look(look);
        ask(&mut drawing)
    };
    let thread = std::thread::Builder::new().name("page".into()).stack_size(STACK).spawn(work).ok()?;
    thread.join().ok().flatten()
}

/// None if nobody can draw it.
async fn run(html: &str, mut asked: UnboundedReceiver<Ask>, say: &dyn Fn(Said)) -> Option<()> {
    let mut drawing = Drawing::new(html, &[])?;
    let mut shown = 0. ..0.;
    let (mut over, mut selected) = (Over::default(), String::new());
    while let Some(first) = asked.next().await {
        let (mut next, mut point) = (Some(first), None);
        // What waits belongs together, and only the last look and place of the pointer count.
        while let Some(ask) = next {
            match ask {
                Ask::Picture(number, content) => drawing.picture(number, content),
                Ask::Look(look) => drawing.look(look),
                Ask::Show(part) => shown = part,
                Ask::Point(x, y) => point = Some((x, y)),
                Ask::Press { x, y, clicks } => drawing.press(x, y, clicks),
                Ask::Drag(x, y) => drawing.drag(x, y),
                Ask::SelectAll => drawing.select_all(),
                Ask::Clear => drawing.clear(),
            }
            next = asked.next().now_or_never().flatten();
        }
        if let Some(height) = drawing.lay_out()? {
            say(Said::Height(height));
        }
        if let Some((x, y)) = point {
            let new = drawing.at(x, y);
            if new != over {
                over = new;
                say(Said::Over(over.clone()));
            }
        }
        let new = drawing.selected();
        if new != selected {
            selected = new;
            say(Said::Selected(selected.clone()));
        }
        drawing.draw(&shown, say);
    }
    Some(())
}
