//! Draws a part of the map into a file, to look at the colours:
//! `cargo run -p hub-map --features draw --example map -- <folder with pieces> 59.913,10.752 14.5 dark out.png`

use std::{fs, time::Instant};

use hub_map::{Frame, Lettering, Map, Pack, Palette, Piece, Spot, Town, describe, draw, labels};
use image::{Rgba, RgbaImage, imageops};

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [folder, spot, zoom, look, file] = arguments.as_slice() else {
        panic!("which folder, where, how close, light or dark, and which file?")
    };
    let (latitude, longitude) = spot.split_once(',').expect("two numbers");
    let spot = Spot { latitude: latitude.parse().unwrap(), longitude: longitude.parse().unwrap() };
    let palette = if look == "dark" { Palette::DARK } else { Palette::LIGHT };
    let map = Map::default();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_stem().unwrap().to_str().unwrap().to_owned();
        if name == "town" {
            let town: Town = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            map.add_town(Town::with(spot), town.into());
            continue;
        }
        let numbers: Vec<u32> = name.split('-').map(|part| part.parse().unwrap()).collect();
        let piece = Piece { level: numbers[0] as u8, x: numbers[1], y: numbers[2] };
        map.add(piece, Pack::open(fs::read(path).unwrap().into()).unwrap(), usize::MAX);
    }
    let zoom: f64 = zoom.parse().unwrap();
    let frame = Frame { center: spot.on_map(), zoom, width: 1000., height: 700., scale: 1.5 };
    let (wide, high) = (1500, 1050);
    let mut all = RgbaImage::from_pixel(wide, high, Rgba([255, 0, 255, 255]));
    let size = (512. * (zoom - zoom.floor()).exp2() * 1.5).round();
    for tile in frame.tiles() {
        let start = Instant::now();
        let Some(source) = map.best(tile) else { continue };
        let shapes = map.shapes(source).unwrap();
        let read = start.elapsed();
        let picture = draw(&shapes, source, tile, size as u32, 1.5, &palette);
        println!("{tile:?}: read in {read:?}, drawn in {:?}", start.elapsed() - read);
        let (x, y) = frame.place(tile.on_map().0);
        let picture = RgbaImage::from_raw(picture.width, picture.height, picture.pixels).unwrap();
        imageops::replace(&mut all, &picture, (x * 1.5).round() as i64, (y * 1.5).round() as i64);
    }
    let fonts = concat!(env!("CARGO_MANIFEST_DIR"), "/../hub-ui/fonts/Inter-");
    let font = |name: &str| -> &'static [u8] { fs::read(format!("{fonts}{name}.ttf")).unwrap().leak() };
    let letters = Lettering::new(font("Medium"), font("SemiBold")).unwrap();
    let start = Instant::now();
    let names = labels(&map, &frame, &letters, &palette, &[]).unwrap();
    println!("{} sights", names.sights.len());
    let names = names.picture;
    println!("names in {:?}", start.elapsed());
    for (under, over) in all.pixels_mut().zip(names.pixels.as_chunks::<4>().0) {
        for channel in 0..3 {
            let behind = u32::from(under.0[channel]) * (255 - u32::from(over[3])) / 255;
            under.0[channel] = (u32::from(over[channel]) + behind).min(255) as u8;
        }
    }
    println!("{:?}", describe(&map, spot, 0.));
    all.save(file).unwrap();
}
