//! Compares with the original implementation. `reference.py` in this folder explains how to get the files.

use std::path::Path;

use hub_vision::{SIGLIP2_BASE, SIGLIP2_LARGE, Vector, Vision};

#[derive(serde::Deserialize)]
struct Reference {
    images: Vec<String>,
    texts: Vec<String>,
    zi: Vec<Vec<f32>>,
    zt: Vec<Vec<f32>>,
}

#[tokio::test]
#[ignore = "needs the model and the reference, which are large"]
async fn sees_and_reads_like_the_original() {
    let folder = std::env::var("HUB_TEST_VISION").unwrap();
    let folder = Path::new(&folder);
    let reference: Reference = serde_json::from_slice(&std::fs::read(folder.join("ref.json")).unwrap()).unwrap();
    let kind = if std::env::var_os("HUB_TEST_LARGE").is_some() { &SIGLIP2_LARGE } else { &SIGLIP2_BASE };
    let vision = Vision::open(kind, folder).await.unwrap();
    for (name, expected) in reference.images.iter().zip(&reference.zi) {
        let start = std::time::Instant::now();
        let picture = image::open(folder.join(format!("{name}.png"))).unwrap();
        let similarity = vision.picture(picture).await.unwrap().similarity(&Vector::new(expected));
        println!("{name}: {similarity} after {:?}", start.elapsed());
        assert!(similarity > 0.9999, "{name}: {similarity}");
    }
    for (text, expected) in reference.texts.iter().zip(&reference.zt) {
        let start = std::time::Instant::now();
        let similarity = vision.text(text).await.unwrap().similarity(&Vector::new(expected));
        println!("{text:.30}: {similarity} after {:?}", start.elapsed());
        assert!(similarity > 0.9999, "{text}: {similarity}");
    }
}
