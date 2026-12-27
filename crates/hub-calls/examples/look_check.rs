//! What others see of somebody at each look, from a made-up camera that sees a photo, and how many pictures a second that
//! gives: `cargo run --release -p hub-calls --example look_check -- photo.jpg folder-for-results`. Opens no real camera.
//! Built with `HOMEHUB_EXTRAS`, it gets the models from there when a look needs them, the way a released app does.

use std::{
    error::Error,
    path::PathBuf,
    time::{Duration, Instant},
};

use futures::FutureExt;
use hub_calls::{Behind, Caller, Chats, Ending, Look, Place, Scene, Setup};
use hub_release::{Source, version};
use uuid::Uuid;
use zeroize::Zeroizing;

/// Nobody is called here.
struct Nobody;

impl Chats for Nobody {
    fn signal(&self, _: Uuid, _: Vec<u8>) {}

    fn key(&self, _: Uuid, _: Uuid) -> Option<(u64, Zeroizing<[u8; 32]>)> {
        None
    }

    fn over(&self, _: Uuid, _: bool, _: Ending) {}
}

fn main() -> Result<(), Box<dyn Error>> {
    tracing_subscriber::fmt().init();
    let mut words = std::env::args_os().skip(1).map(PathBuf::from);
    let (photo, folder) = (words.next().ok_or("which photo?")?, words.next().ok_or("where to?")?);
    let runtime = tokio::runtime::Runtime::new()?;
    if hub_extras::APART {
        let packages = PathBuf::from(std::env::var_os("HOMEHUB_EXTRAS").ok_or("where are the packages?")?);
        hub_extras::keep_in(folder.join("extras"));
        hub_extras::fetch_with(runtime.handle().clone(), move |download, file, heard| {
            println!("downloads {}", download.file);
            let from = Source::Folder(packages.clone());
            async move { from.fetch(&version(), &download, &file, heard).await.map_err(|error| error.to_string()) }
                .boxed()
        });
    }
    let caller = Caller::start(Setup { pretend: true, pretend_view: Some(photo), ..Setup::default() }, Nobody)?;
    let (mut pictures, trouble) = (caller.pictures(Place::Preview), caller.preview_trouble());
    caller.drawn_at(Place::Preview, 1280, 720);
    let _preview = caller.preview();
    let all = Look { behind: Behind::Blurred, light: true };
    let looks = [
        ("room", Look::default()),
        ("blurred", Look { behind: Behind::Blurred, ..Look::default() }),
        ("snow", Look { behind: Behind::Scene(Scene::Snow), ..Look::default() }),
        ("all", all),
    ];
    for (name, look) in looks {
        caller.use_look(look);
        // The first time, the graphics card has to get ready.
        std::thread::sleep(Duration::from_secs(4));
        let (began, mut count, mut last) = (Instant::now(), 0, None);
        while began.elapsed() < Duration::from_secs(5) {
            if pictures.has_changed()? {
                count += 1;
                last = pictures.borrow_and_update().clone();
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        println!("{name}: {} pictures a second, {:?}", count / 5, *trouble.borrow());
        let Some(picture) = last else { continue };
        let mut data = picture.data.clone();
        data.as_chunks_mut::<4>().0.iter_mut().for_each(|pixel| pixel.swap(0, 2));
        let picture = image::RgbaImage::from_raw(picture.width, picture.height, data).ok_or("a broken picture")?;
        picture.save(folder.join(format!("{name}.png")))?;
    }
    Ok(())
}
