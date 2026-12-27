//! Uses real pages in a real browser. Skipped where there is none.

use axum::{Router, extract::RawQuery, response::Html, routing::get};
use hub_browser::{BrowserError, Browsers, Internet, Reach, Sight, Size, Step, ThisComputer};
use uuid::Uuid;

const SHOP: &str = r#"<!doctype html><title>Shop</title><h1>Tea   shop</h1><p>All <b>good</b> teas and <a href="/about">about us</a>.</p>
<table><tr><th>Tea<th>Price</tr><tr><td>Green<td>40 kr</tr></table>
<p style="display:none">Nobody sees this</p>
<form action="/order"><label>Your name <input name="who" required></label>
<select name="kind" aria-label="Kind"><option>Black<option>Green</select>
<label><input type="checkbox" name="gift"> Wrap it</label>
<input type="password" name="secret" placeholder="Password"><button>Order</button></form>
<div id="host"></div><button onclick="this.after('Loaded ' + 'more'); confirm('Really?')">More</button>
<a href="/about" target="_blank">New window</a>
<iframe src="FRAME" width="300" height="200"></iframe>
<script>host.attachShadow({mode:'open'}).innerHTML = '<button>In the shadow</button>'; navigator.webdriver</script>"#;

const HERE: Reach = Reach { this_computer: ThisComputer::Everything, internet: Internet::Only(Vec::new()) };

async fn site() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let shop = SHOP.replace("FRAME", &format!("http://localhost:{port}/frame"));
    let app = Router::new()
        .route("/", get(async move || Html(shop)))
        .route("/dance", get(async || Html("<h1 id=it>Dance</h1><button onclick=\"it.animate([{ marginLeft: 0 }, { marginLeft: '99px' }], 1000)\">Go</button>")))
        .route("/cart", get(async || Html(format!("<form>{}<p>In all 4 999 kr</p><button>Place order</button><p>{}</form>",
            (1..200).map(|n| format!("<p>Thing {n} for {n} kr</p>")).collect::<String>(), "Small print. ".repeat(200)))))
        .route("/about", get(async || Html("<title>About</title><p>Since 1920")))
        .route("/frame", get(async || Html("<button onclick=\"this.textContent='Thanks'\">Accept cookies</button>")))
        .route("/order", get(async |RawQuery(query): RawQuery| Html(format!("<p>Got {}", query.unwrap()))));
    tokio::spawn(async move { axum::serve(listener, app).await });
    format!("http://127.0.0.1:{port}/")
}

/// The number of what is called this.
fn number(text: &str, name: &str) -> u32 {
    let at = text.find(name).unwrap_or_else(|| panic!("no {name} in {text}"));
    let from = text[..at].rfind('[').unwrap() + 1;
    text[from..].split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap()
}

#[tokio::test]
async fn it_reads_and_uses_pages() {
    if !Browsers::is_there() {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let browsers = Browsers::new(folder.path().join("browser"), HERE);
    let (site, me) = (site().await, Uuid::now_v7());
    let tab = browsers.tab(me).await.unwrap();
    let mut tab = tab.lock().await;
    tab.go_to(&site).await.unwrap();
    let seen = tab.look().await.unwrap();
    println!("{}", seen.text);
    assert_eq!(seen.title, "Shop");
    let text = &seen.text;
    assert!(
        text.starts_with("# Tea shop\nAll good teas and [1: about us] .\nTea | Price |\nGreen | 40 kr |\n"),
        "{text}"
    );
    assert!(text.contains("= \"Black\" of Black | Green]") && text.contains("[7 button: In the shadow]"), "{text}");
    assert!(
        !text.contains("Nobody") && text.contains("In a frame from localhost:\n[10001 button: Accept cookies]"),
        "{text}"
    );

    // Frames from other websites, messages, and what is only for the person.
    tab.act(&[Step::Click(10_001), Step::Click(number(text, "More]"))]).await.unwrap();
    let seen = tab.look().await.unwrap();
    assert!(seen.text.contains("Thanks") && seen.text.contains("Loaded more"), "{}", seen.text);
    assert_eq!(seen.notes, ["A message popped up: “Really?”, and it was answered with OK"]);

    // A new page, and back.
    tab.act(&[Step::Click(number(text, "New window"))]).await.unwrap();
    let about = tab.look().await.unwrap();
    assert!(about.text == "Since 1920" && about.notes.len() == 1, "{about:?}");
    tab.act(&[Step::Back]).await.unwrap();

    // A whole form.
    tab.act(&[
        Step::Type { into: number(text, "Your name"), text: "Åsa & Bo".into(), enter: false },
        // Whoever makes a page has to try all of it.
        Step::Type { into: number(text, "Password"), text: "x".into(), enter: false },
        Step::Choose { from: number(text, "Kind"), option: "green".into() },
        Step::Click(number(text, "Wrap it")),
        Step::Click(number(text, "Order]")),
    ])
    .await
    .unwrap();
    let done = tab.look().await.unwrap();
    assert_eq!(done.text, "Got who=%C3%85sa+%26+Bo&kind=Green&gift=on&secret=x");
    assert!(matches!(tab.act(&[Step::Click(999)]).await, Err(BrowserError::Page(_))));
    drop(tab);
    browsers.stop().await;
}

#[tokio::test]
async fn what_stands_before_a_button_is_seen_on_a_long_page() {
    if !Browsers::is_there() {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let browsers = Browsers::new(folder.path().join("browser"), HERE);
    let tab = browsers.tab(Uuid::now_v7()).await.unwrap();
    let mut tab = tab.lock().await;
    tab.go_to(&(site().await + "cart")).await.unwrap();
    let button = number(&tab.look().await.unwrap().text, "Place order");
    let around = tab.plan(&Step::Click(button)).await.unwrap().around;
    assert!(
        around.starts_with('…') && around.contains("Thing 199 for 199 kr\nIn all 4 999 kr\nPlace order\nSmall"),
        "{around}"
    );
}

#[tokio::test]
async fn devices_at_home_are_out_of_reach() {
    if !Browsers::is_there() {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let browsers = Browsers::new(folder.path().join("browser"), Reach::PUBLIC);
    let site = site().await;
    let tab = browsers.tab(Uuid::now_v7()).await.unwrap();
    let mut tab = tab.lock().await;
    for address in [site.as_str(), "http://192.168.1.1/", "https://[::1]:443/", "http://localhost/"] {
        let _ = tab.go_to(address).await;
        let seen = tab.look().await.unwrap();
        assert!(!seen.text.contains("Tea"), "{address}: {seen:?}");
    }
    assert!(tab.go_to("file:///etc/passwd").await.is_err() && tab.go_to("chrome://version").await.is_err());
    drop(tab);
    browsers.stop().await;
}

#[tokio::test]
async fn people_see_what_happens_and_the_ai_hears_what_goes_wrong() {
    if !Browsers::is_there() {
        return;
    }
    const PAGE: &str = r#"<!doctype html><title>Clock</title><style>body { margin: 0; background: #c00 }</style>
        <button style="position: absolute; left: 100px; top: 50px; width: 80px; height: 40px"
            onclick="document.title = 'Pressed'; document.body.style.background = '#00c'; history.pushState({}, '', '#blue')">Go</button>
        <label>Alarm <input type="time" oninput="said.textContent = 'Rings at ' + this.value"></label><p id="said"></p>
        <script>
            console.log('Hello', { a: 1 }, 3); console.log('tick'); console.log('tick');
            fetch('https://example.com/time').catch(() => console.warn('No time'));
            fetch('/nothing');
            missing.thing;
        </script>"#;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let site = format!("http://clock.localhost:{}/", listener.local_addr().unwrap().port());
    let app = Router::new().route("/", get(async || Html(PAGE)));
    tokio::spawn(async move { axum::serve(listener, app).await });

    let folder = tempfile::tempdir().unwrap();
    let browsers = Browsers::new(folder.path().join("browser"), HERE).sharp(2.);
    let tab = browsers.tab(Uuid::now_v7()).await.unwrap();
    let mut tab = tab.lock().await;
    tab.go_to(&site).await.unwrap();
    let seen = tab.look().await.unwrap();
    let console = seen.console.join("\n");
    println!("{console}\n{:?}", seen.notes);
    assert!(
        console.contains("log: Hello Object 3 (") && console.contains("log: tick (") && console.contains("(2 times)")
    );
    assert!(
        console.contains("missing is not defined") && console.contains("404") && console.contains("warning: No time")
    );
    assert_eq!(seen.notes, ["The page tried to load something from example.com, which isn't allowed."]);

    let come_and_go = async || {
        let mut sights = tab.view().sights();
        let view = tab.view();
        let film = tokio::spawn(async move { view.film().await });
        let frame = async { while !matches!(sights.recv().await.unwrap(), Sight::Frame(_)) {} };
        tokio::time::timeout(std::time::Duration::from_secs(5), frame).await.unwrap();
        film.abort();
    };
    come_and_go().await;
    come_and_go().await;
    let view = tab.view();
    let mut sights = view.sights();
    let film = tokio::spawn(async move { view.film().await });
    let view = tab.view();
    come_and_go().await;
    view.set_size(Size { width: 400, height: 300, is_phone: false });
    let color = |sight: &Sight| match sight {
        Sight::Frame(picture) => {
            let picture = image::load_from_memory(picture).unwrap().to_rgb8();
            let [red, _, blue] = picture.get_pixel(5, 5).0;
            Some((picture.dimensions(), red > 150, blue > 150))
        }
        _ => None,
    };
    let next = async |sights: &mut tokio::sync::broadcast::Receiver<Sight>, right: &dyn Fn(&Sight) -> bool| {
        let wait = async {
            loop {
                let sight = sights.recv().await.unwrap();
                if right(&sight) {
                    return sight;
                }
            }
        };
        tokio::time::timeout(std::time::Duration::from_secs(10), wait).await.unwrap()
    };
    next(&mut sights, &|sight| color(sight) == Some(((800, 600), true, false))).await;
    // Pressed by a person.
    view.press(hub_browser::Press::Down, (140., 70.), 1);
    view.press(hub_browser::Press::Up, (140., 70.), 1);
    next(&mut sights, &|sight| color(sight) == Some(((800, 600), false, true))).await;
    // And by the AI, which shows where.
    let seen = tab.look().await.unwrap();
    tab.act(&[Step::Click(number(&seen.text, "Go]"))]).await.unwrap();
    let at = next(&mut sights, &|sight| matches!(sight, Sight::Pointer(_))).await;
    assert!(matches!(at, Sight::Pointer((140., 70.))), "{at:?}");
    let page = next(&mut sights, &|sight| matches!(sight, Sight::Page { .. })).await;
    assert!(
        matches!(&page, Sight::Page { address, title } if address.ends_with("#blue") && title == "Pressed"),
        "{page:?}"
    );
    let picture = image::load_from_memory(&tab.picture(85).await.unwrap()).unwrap();
    assert_eq!((picture.width(), picture.height()), (800, 600));

    // While pictures are taken, nobody's size is forgotten.
    let seen = tab.look().await.unwrap();
    let alarm = |text: &str| Step::Type { into: number(&seen.text, "Alarm"), text: text.into(), enter: false };
    tab.act(&[alarm("07:15")]).await.unwrap();
    assert!(tab.look().await.unwrap().text.contains("Rings at 07:15"));
    // The numbers stay when the same page comes again.
    tab.reload().await.unwrap();
    tab.act(&[alarm("08:00")]).await.unwrap();
    assert!(tab.look().await.unwrap().text.contains("Rings at 08:00"));
    let problem = tab.act(&[alarm("quarter past seven")]).await.unwrap_err().to_string();
    assert!(problem.contains("Use the format 18:30"), "{problem}");
    for width in [500, 600, 450, 700] {
        let view = tab.view();
        let (picture, ()) = tokio::join!(tab.picture(85), async { view.set_size(Size { width, ..view.size() }) });
        picture.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        let picture = image::load_from_memory(&tab.picture(85).await.unwrap()).unwrap();
        assert_eq!(picture.width(), width * 2);
    }
    drop(tab);
    browsers.stop().await;
    assert!(film.await.unwrap().is_err());
}

#[tokio::test]
async fn a_page_that_is_loaded_again_is_never_the_old_one() {
    if !Browsers::is_there() {
        return;
    }
    // Pages like to hide the circles of the browser and draw their own.
    const PAGE: &str = r#"<!doctype html><title>Recipes</title><h1>TITLE</h1>
        <style>.ghost input { opacity: 0; position: absolute } .gone input { display: none } label { display: block }</style>
        <div class="ghost"><input type="radio" name="dish" id="soup" checked><label for="soup">Soup</label>
            <input type="radio" name="dish" id="waffles"><label for="waffles">Waffles</label></div>
        <label class="gone"><input type="checkbox" onchange="said.textContent = 'Vegetarian: ' + this.checked"> No meat</label>
        <p id="said"></p>"#;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let site = format!("http://127.0.0.1:{}/", listener.local_addr().unwrap().port());
    let edits = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let now = edits.clone();
    let page = async move || {
        let edit = now.load(std::sync::atomic::Ordering::Relaxed);
        // The first of them take the longest.
        tokio::time::sleep(std::time::Duration::from_millis(if edit == 0 { 0 } else { 1200 - edit * 200 })).await;
        Html(PAGE.replace("TITLE", &format!("Edit {edit}")))
    };
    let app = Router::new().route("/", get(page));
    tokio::spawn(async move { axum::serve(listener, app).await });

    let folder = tempfile::tempdir().unwrap();
    let browsers = Browsers::new(folder.path().join("browser"), HERE);
    let tab = browsers.tab(Uuid::now_v7()).await.unwrap();
    let mut tab = tab.lock().await;
    tab.go_to(&site).await.unwrap();
    assert!(tab.look().await.unwrap().text.contains("Edit 0"));
    let view = tab.view();
    let mut sights = view.sights();
    let film = tokio::spawn(async move { view.film().await });
    for edit in 1..=4 {
        edits.store(edit, std::sync::atomic::Ordering::Relaxed);
        tab.reload().await.unwrap();
    }
    let text = tab.look().await.unwrap().text;
    assert!(text.contains("Edit 4"), "{text}");
    assert!(text.contains("radio: Soup (on)]") && text.contains("radio: Waffles]"), "{text}");
    tab.act(&[Step::Click(number(&text, "Waffles")), Step::Click(number(&text, "No meat"))]).await.unwrap();
    let text = tab.look().await.unwrap().text;
    assert!(text.contains("radio: Soup]") && text.contains("radio: Waffles (on)]"), "{text}");
    assert!(text.contains("checkbox: No meat (on)]") && text.contains("Vegetarian: true"), "{text}");
    // Whoever looks on still sees it.
    while sights.try_recv().is_ok() {}
    tab.act(&[Step::Click(number(&text, "No meat"))]).await.unwrap();
    let frame = async { while !matches!(sights.recv().await.unwrap(), Sight::Frame(_)) {} };
    tokio::time::timeout(std::time::Duration::from_secs(5), frame).await.unwrap();
    assert!(!film.is_finished());
    drop(tab);
    browsers.stop().await;
}

#[tokio::test]
async fn whoever_looks_on_sees_a_page_from_the_beginning() {
    if !Browsers::is_there() {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let browsers = Browsers::new(folder.path().join("browser"), HERE);
    let site = site().await;
    let look = async || {
        let me = Uuid::now_v7();
        let tab = browsers.tab(me).await.unwrap();
        let mut tab = tab.lock().await;
        let (view, mut sights) = (tab.view(), tab.view().sights());
        let film = tokio::spawn(async move { view.film().await });
        // One page takes the place of another while it is filmed.
        for address in [site.clone(), site.replace("127.0.0.1", "localhost"), format!("{site}about")] {
            tab.go_to(&address).await.unwrap();
        }
        assert_eq!(tab.look().await.unwrap().text, "Since 1920");
        let about =
            async { while !matches!(sights.recv().await.unwrap(), Sight::Page { title, .. } if title == "About") {} };
        tokio::time::timeout(std::time::Duration::from_secs(5), about).await.unwrap();
        assert!(!film.is_finished());
        drop(tab);
        browsers.close(me).await;
    };
    futures::future::join_all((0..8).map(|_| look())).await;
    browsers.stop().await;
}

#[tokio::test]
async fn a_page_at_rest_is_sharp() {
    if !Browsers::is_there() {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let browsers = Browsers::new(folder.path().join("browser"), HERE);
    let tab = browsers.tab(Uuid::now_v7()).await.unwrap();
    let mut tab = tab.lock().await;
    let (view, mut sights) = (tab.view(), tab.view().sights());
    let _film = tokio::spawn(async move { view.film().await });
    // Whether each picture is sharp, until nothing comes any more after a sharp one. A slow computer takes a while.
    let mut frames = async || {
        let mut frames: Vec<bool> = Vec::new();
        let since = std::time::Instant::now();
        while since.elapsed().as_secs() < 30 {
            match tokio::time::timeout(std::time::Duration::from_millis(1500), sights.recv()).await {
                Ok(Ok(Sight::Frame(picture))) => frames.push(picture.starts_with(b"\x89PNG")),
                Ok(_) => {}
                Err(_) if frames.last() != Some(&false) => break,
                Err(_) => {}
            }
        }
        frames
    };
    tab.go_to(&(site().await + "dance")).await.unwrap();
    let go = number(&tab.look().await.unwrap().text, "Go");
    assert_eq!(frames().await.last(), Some(&true));
    // Nothing has changed since then, so nothing comes any more.
    assert_eq!(frames().await.len(), 0);
    tab.act(&[Step::Click(go)]).await.unwrap();
    let moving = frames().await;
    assert!(moving.iter().filter(|is_sharp| !**is_sharp).count() > 5, "{moving:?}");
    assert_eq!(moving.last(), Some(&true));
}
