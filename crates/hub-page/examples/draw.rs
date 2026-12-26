//! Draws a page into a picture, to see what it looks like: `draw <page.html> <picture.png> [width] [dark|clear] [130%]`. Every
//! picture in it is the one in `PICTURE`.

use std::{sync::mpsc, time::Instant};

use hub_page::{Look, PIECE, Page, Paper, Reading, Said};

fn main() {
    let mut args = std::env::args().skip(1);
    let (page, to) = (args.next().expect("a page"), args.next().expect("where to put the picture"));
    let rest: Vec<String> = args.collect();
    let width = rest.iter().find_map(|word| word.parse().ok()).unwrap_or(700.);
    let paper = match rest.iter().find(|word| *word == "dark" || *word == "clear").map(String::as_str) {
        Some("dark") => Paper::Toned([0x20, 0x21, 0x24]),
        Some(_) => Paper::Clear([0xff; 3]),
        None => Paper::White,
    };
    let text =
        rest.iter().find_map(|word| word.strip_suffix('%')?.parse().ok()).map_or(1., |percent: f32| percent / 100.);
    let html = std::fs::read_to_string(page).expect("the page is there");
    let count = html.matches("picture:").count() as u32;
    let (say, said) = mpsc::channel();
    let begun = Instant::now();
    let page = Page::open(html, move |what| drop(say.send(what)));
    let picture = std::env::var("PICTURE").ok().map(|path| std::fs::read(path).expect("the picture is there"));
    (0..count).for_each(|number| page.picture(number, picture.clone()));
    let reading = Reading { size: 16. * text, small: 8.7 * text, line: 544. * text, font: None, link: [0, 104, 218] };
    page.look(Look { width, scale: 2., text, reading, paper, hides_earlier: false });
    page.show(0. ..100_000.);
    let mut whole = None;
    for what in said {
        match what {
            Said::Height(height) => {
                println!("{height} high after {:?}", begun.elapsed());
                whole = Some(image::RgbaImage::new((width * 2.) as u32, (height * 2.).ceil() as u32));
            }
            Said::Piece(mut piece) => {
                let whole = whole.as_mut().expect("the height comes first");
                piece.pixels.chunks_exact_mut(4).for_each(|pixel| pixel.swap(0, 2));
                let pixels =
                    image::RgbaImage::from_raw(piece.width, piece.height, piece.pixels).expect("all are there");
                image::imageops::replace(whole, &pixels, 0, i64::from(piece.number * PIECE));
                if piece.number * PIECE + piece.height >= whole.height() {
                    println!("drawn after {:?}", begun.elapsed());
                    whole.save(&to).expect("there is room for it");
                    return;
                }
            }
            Said::Failed => panic!("nobody can draw this"),
            Said::Over(_) | Said::Selected(_) | Said::Gone(_) => {}
        }
    }
}
