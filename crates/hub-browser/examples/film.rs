//! How smooth a program looks on this computer, and how fast it answers:
//!
//! `cargo run --release -p hub-browser --example film`
//!
//! It opens no window. The pictures go the same way as in the app, up to the pixels that the graphics card gets there.

use std::{sync::Arc, time::Duration};

use hub_browser::{Browsers, MouseButton, Press, Reach, Sight, Size, View};
use hub_sealed::{Begin, Said};
use tokio::{sync::broadcast::Receiver, time::Instant};

/// Draws as often as it can, and says how often that was.
const MOVES: &str = r"<script type='module'>
    const canvas = hub.box.appendChild(document.createElement('canvas')), pen = canvas.getContext('2d');
    canvas.width = innerWidth * devicePixelRatio, canvas.height = innerHeight * devicePixelRatio;
    canvas.style.cssText = 'width:100%;height:100%';
    let drawn = 0;
    setInterval(() => (hub.keep(drawn), drawn = 0), 1000);
    requestAnimationFrame(function draw(now) {
        const { width, height } = canvas, sky = pen.createLinearGradient(0, 0, width, height);
        sky.addColorStop(0, `hsl(${now / 20} 70% 55%)`), sky.addColorStop(1, `hsl(${now / 20 + 90} 70% 30%)`);
        pen.fillStyle = sky, pen.fillRect(0, 0, width, height);
        for (let ball = 0; ball < 60; ball++) {
            pen.fillStyle = `hsl(${ball * 40} 90% 70%)`, pen.beginPath();
            pen.arc((0.5 + 0.45 * Math.sin(now / 700 + ball)) * width, (0.5 + 0.45 * Math.cos(now / 900 + ball * 2)) * height, 24, 0, 7);
            pen.fill();
        }
        drawn++;
        requestAnimationFrame(draw);
    });
</script>";

/// Changes its color with every press.
const ANSWERS: &str = r"<script type='module'>
    let dark = false;
    addEventListener('pointerdown', () => (dark = !dark, document.body.style.background = dark ? '#123' : '#edc'));
    document.body.style.background = '#edc';
</script>";

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let folder = tempfile::tempdir()?;
    for (scale, width, height) in [(1., 640, 400), (1.5, 640, 400), (2., 640, 400), (1.5, 1400, 900)] {
        let browsers = Browsers::new(folder.path().into(), Reach::PUBLIC).sharp(scale);
        let size = Size { width, height, is_phone: false };
        println!("{width} x {height} at {scale}");
        moves(&browsers, size).await?;
        answers(&browsers, size).await?;
        browsers.stop().await;
    }
    Ok(())
}

async fn moves(browsers: &Browsers, size: Size) -> Result<(), Box<dyn std::error::Error>> {
    let begin = Begin { page: MOVES.into(), ..Begin::default() };
    let (sealed, mut says) = browsers.seal(&begin, size, Arc::new(|_| Box::pin(async { None }))).await?;
    let mut sights = filmed(sealed.view());
    tokio::time::sleep(Duration::from_secs(2)).await;
    while says.try_recv().is_ok() {}
    while sights.try_recv().is_ok() {}
    let (began, mut last) = (Instant::now(), Instant::now());
    let (mut shown, mut longest, mut reading, mut bytes) = (0_u32, Duration::ZERO, Duration::ZERO, 0);
    while began.elapsed() < Duration::from_secs(5) {
        let picture = next(&mut sights).await?;
        let before = Instant::now();
        read(&picture)?;
        reading += before.elapsed();
        bytes += picture.len();
        longest = longest.max(std::mem::replace(&mut last, Instant::now()).elapsed());
        shown += 1;
    }
    let seconds = began.elapsed().as_secs_f32();
    let mut drawn = vec![];
    while let Ok(said) = says.try_recv() {
        if let Said::Keep { value } = said {
            drawn.push(value.to_string());
        }
    }
    println!(
        "  moves: {:.0} pictures a second, it drew {}. The longest wait was {longest:.0?}. To read one took {:.1?}, {} KB",
        shown as f32 / seconds,
        drawn.join(", "),
        reading / shown.max(1),
        bytes / 1024 / shown.max(1) as usize,
    );
    Ok(())
}

async fn answers(browsers: &Browsers, size: Size) -> Result<(), Box<dyn std::error::Error>> {
    let begin = Begin { page: ANSWERS.into(), ..Begin::default() };
    let (sealed, _says) = browsers.seal(&begin, size, Arc::new(|_| Box::pin(async { None }))).await?;
    let view = sealed.view().clone();
    let mut sights = filmed(&view);
    let mut waits = vec![];
    for number in 0..20 {
        // At different moments between two pictures.
        tokio::time::sleep(Duration::from_millis(400 + number * 7)).await;
        while sights.try_recv().is_ok() {}
        let before = Instant::now();
        view.press_with(MouseButton::Left, Press::Down, (50., 50.), 1);
        read(&next(&mut sights).await?)?;
        waits.push(before.elapsed());
        view.press_with(MouseButton::Left, Press::Up, (50., 50.), 1);
    }
    waits.sort();
    println!("  answers after {:.0?}, one in ten after {:.0?} or more", waits[10], waits[18]);
    Ok(())
}

fn filmed(view: &View) -> Receiver<Sight> {
    let sights = view.sights();
    let view = view.clone();
    tokio::spawn(async move { view.film().await });
    sights
}

async fn next(sights: &mut Receiver<Sight>) -> Result<Arc<Vec<u8>>, Box<dyn std::error::Error>> {
    loop {
        if let Ok(Sight::Frame(picture)) = tokio::time::timeout(Duration::from_secs(5), sights.recv()).await? {
            return Ok(picture);
        }
    }
}

fn read(picture: &[u8]) -> Result<image::RgbaImage, image::ImageError> {
    Ok(image::load_from_memory(picture)?.into_rgba8())
}
