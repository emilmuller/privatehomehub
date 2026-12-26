//! What a released app does. It has none of the extras in it, so this needs their packages, and `HOMEHUB_EXTRAS` says
//! where they are. The workflow Release runs it with the ones that people get. Without them there is nothing to try.

use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
};

use futures::{FutureExt, channel::oneshot, future::join};
use hub_extras::{APART, Extra, coming, fetch_with, keep_in, needed, try_again};
use hub_release::{Source, version};

static IS_THERE: AtomicBool = AtomicBool::new(false);
static ASKED: AtomicUsize = AtomicUsize::new(0);

/// Most of those who wait in the app do it on a thread that belongs to no runtime.
fn on_a_thread<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> impl Future<Output = T> {
    let (tell, told) = oneshot::channel();
    std::thread::spawn(move || tell.send(work()));
    told.map(|result| result.expect("the thread ends well"))
}

#[tokio::test(flavor = "multi_thread")]
async fn extras_come_when_somebody_needs_them() {
    if !APART {
        return;
    }
    let packages = PathBuf::from(std::env::var_os("HOMEHUB_EXTRAS").expect("the packages it was built with"));
    let folder = tempfile::tempdir().unwrap();
    let kept = folder.path().join("extras");
    std::fs::create_dir_all(kept.join("of another version")).unwrap();
    keep_in(kept.clone());
    fetch_with(tokio::runtime::Handle::current(), move |download, file, heard| {
        let from = Source::Folder(packages.clone());
        async move {
            ASKED.fetch_add(1, Relaxed);
            if !IS_THERE.load(Relaxed) {
                return Err("nobody can be reached".to_owned());
            }
            from.fetch(&version(), &download, &file, heard).await.map_err(|error| error.to_string())
        }
        .boxed()
    });

    let moon = Extra::named("moon").unwrap();
    assert!(!moon.is_here());
    assert!(moon.get().await.is_err());
    let (_needed, need) = needed();
    let both = tokio::spawn(join(on_a_thread(move || moon.wait(need).unwrap()), moon.get_sometime()));
    let mut now = coming();
    now.wait_for(|now| now.iter().any(|coming| coming.extra == moon && coming.failed)).await.unwrap();
    IS_THERE.store(true, Relaxed);
    let before = ASKED.load(Relaxed);
    try_again();
    let (files, _) = both.await.unwrap();
    assert_eq!(ASKED.load(Relaxed), before + 1, "both wait for the same download");
    assert!(files.read("moon.jpg").unwrap().starts_with(&[0xff, 0xd8]));
    assert!(now.wait_for(Vec::is_empty).await.is_ok());

    for name in [
        "mars",
        "northern-lights",
        "snowy-church",
        "winter-forest",
        "cherry-blossoms",
        "lofoten",
        "beech-forest",
        "udaipur",
    ] {
        assert!(Extra::named(name).unwrap().get().await.unwrap().has(&format!("{name}.jpg")), "{name}");
    }
    for (extra, file) in [
        (Extra::NOISE_CANCELLATION, "noise.onnx"),
        (Extra::BACKGROUND_EFFECTS, "medium.bin"),
        (Extra::SMALL_BACKGROUND_EFFECTS, "small.bin"),
    ] {
        assert!(extra.get().await.unwrap().read(file).is_ok(), "{file}");
    }
    assert!(Extra::DIAGRAMS.get().await.unwrap().program("homehub-diagrams").is_ok());
    assert!(!kept.join("of another version").exists());

    // Somebody tidied up.
    let asked = ASKED.load(Relaxed);
    std::fs::remove_file(kept.join(moon.download().unwrap().fingerprint).join("moon.jpg")).unwrap();
    assert!(files.read("moon.jpg").is_err());
    let (_needed, need) = needed();
    let again = on_a_thread(move || moon.wait(need)).await.unwrap();
    assert!(again.read("moon.jpg").is_ok());
    assert_eq!(ASKED.load(Relaxed), asked + 1);

    // Nobody needs it any more.
    std::fs::remove_dir_all(kept.join(moon.download().unwrap().fingerprint)).unwrap();
    IS_THERE.store(false, Relaxed);
    let (needed, need) = needed();
    let waits = tokio::spawn(on_a_thread(move || moon.wait(need).is_none()));
    now.wait_for(|now| now.iter().any(|coming| coming.failed)).await.unwrap();
    drop(needed);
    assert!(waits.await.unwrap());
    assert!(now.wait_for(Vec::is_empty).await.is_ok());
}
