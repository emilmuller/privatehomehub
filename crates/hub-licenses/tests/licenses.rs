//! Whoever adds a package finds out here whether we may use it.

use hub_licenses::licenses;
use spdx::{Expression, ParseMode};

/// What asks for no more than its text and a name, or for changes to its own files. One of these has to be enough for
/// each work. The GPL isn't here: with a work of others that is under it, we could never choose a freer license ourselves.
const FINE: &[&str] = &[
    "0BSD",
    "Apache-2.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "BSL-1.0",
    "CC-BY-4.0",
    "CC0-1.0",
    "CDLA-Permissive-2.0",
    "ISC",
    "MIT",
    "MPL-2.0",
    "NCSA",
    "ODbL-1.0",
    "OFL-1.1",
    "Unicode-3.0",
    "Unlicense",
    "Zlib",
];
/// Our own, and what SPDX has no name for. Somebody has read these.
const READ: &[(&str, &str)] = &[
    ("Private Home Hub", "AGPL-3.0-only"),
    // The MIT license.
    ("nom-exif", "See the text"),
    ("Microsoft Visual C++ Runtime", "Microsoft Visual Studio distributable code"),
    ("Pictures of the earth by NASA", "Public domain"),
    ("Maps of the moon and of Mars", "Public domain"),
    ("Photo of the northern lights", "Unsplash License"),
    ("Photo of the winter forest", "Unsplash License"),
    ("Photo of the cherry blossoms", "Unsplash License"),
    ("Photo of Lofoten", "Unsplash License"),
    ("Photo of the beech forest", "Unsplash License"),
    ("Photo of the snowy church", "Unsplash License"),
    ("Photo of Udaipur", "Unsplash License"),
];

#[test]
fn everything_in_the_programs_may_be_used() {
    let not_fine = |work: &&hub_licenses::Work| {
        let is_fine = Expression::parse_mode(&work.license, ParseMode::LAX)
            .is_ok_and(|license| license.evaluate(|it| it.license.id().is_some_and(|id| FINE.contains(&id.name))));
        !is_fine && !READ.contains(&(&work.name, &work.license))
    };
    let not_fine: Vec<_> = licenses().works.iter().filter(not_fine).map(|it| (it.title(), &it.license)).collect();
    assert!(not_fine.is_empty(), "nobody has checked whether we may use these: {not_fine:?}");
}

#[test]
fn every_work_has_the_text_of_its_license() {
    let all = licenses();
    let without: Vec<String> =
        all.works.iter().filter(|work| all.of(work).next().is_none()).map(|work| work.title()).collect();
    assert!(without.is_empty(), "no text for the license of {without:?}");
}

/// One from each place that they come from.
#[test]
fn nothing_is_left_out() {
    let all = licenses();
    let find =
        |name: &str| all.works.iter().find(|work| work.name == name).unwrap_or_else(|| panic!("{name} is missing"));
    let text = |name: &str| all.of(find(name)).collect::<String>();
    assert!(all.works.len() > 1_000, "there are only {}", all.works.len());
    assert!(all.of(&all.works[0]).any(|text| text.contains("GNU AFFERO GENERAL PUBLIC LICENSE")));
    // The app, the hub, and our own copy of a package.
    assert!(text("gpui-kit").contains("Apache License"));
    assert!(text("sqlx").contains("MIT"));
    assert!(text("gpui-fast").contains("Apache License"));
    // Fonts, models, tables and what every program has in it.
    assert!(text("Inter").contains("SIL OPEN FONT LICENSE"));
    assert!(text("DeepFilterNet").contains("Hendrik Schröter"));
    assert!(text("Longpipe").contains("Model Weights"));
    assert!(text("GeoNames").contains("Attribution 4.0 International"));
    assert!(text("Rust standard library").contains("Permission is hereby granted"));

    let mut written = Vec::new();
    all.write(&mut written).unwrap();
    let written = String::from_utf8(written).unwrap();
    assert!(all.texts.iter().all(|text| written.contains(text.as_str())));
}

/// People see their names, and nobody has to see how to write to them.
#[test]
fn authors_have_no_addresses() {
    let with: Vec<&String> =
        licenses().works.iter().filter_map(|it| it.by.as_ref()).filter(|by| by.contains('@')).collect();
    assert!(with.is_empty(), "{with:?}");
}
