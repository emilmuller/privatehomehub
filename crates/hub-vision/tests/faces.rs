//! Looks at photos of people one knows.

use std::{path::Path, sync::Arc};

use hub_vision::{Faces, find_faces};

#[tokio::test]
#[ignore = "needs HUB_TEST_FACES, a folder with photos, and downloads a model into it"]
async fn faces() {
    let folder = std::env::var("HUB_TEST_FACES").unwrap();
    let folder = Path::new(&folder);
    let faces = Faces::open(folder).await.unwrap();
    let mut all = Vec::new();
    let mut names: Vec<_> = std::fs::read_dir(folder.join("photos")).unwrap().map(|it| it.unwrap().path()).collect();
    names.sort();
    for path in names {
        let picture = Arc::new(image::open(&path).unwrap().to_rgb8());
        let start = std::time::Instant::now();
        let found = find_faces(picture.clone()).await.unwrap();
        println!("{} {:?}: {} faces after {:?}", path.display(), picture.dimensions(), found.len(), start.elapsed());
        for (n, face) in found.into_iter().enumerate() {
            let start = std::time::Instant::now();
            let vector = faces.describe(picture.clone(), face).await.unwrap();
            println!("  {:.2} {:.2} {:.2} {:.2} {:?}", face.x, face.y, face.width, face.height, start.elapsed());
            all.push((format!("{} {n}", path.file_stem().unwrap().to_string_lossy()), vector));
        }
    }
    for (name, vector) in &all {
        let similar: Vec<String> = all.iter().map(|(_, other)| format!("{:5.2}", vector.similarity(other))).collect();
        println!("{name:>24} {}", similar.join(" "));
    }
}
