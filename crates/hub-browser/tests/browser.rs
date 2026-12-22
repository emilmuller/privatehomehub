//! Uses real pages in a real browser. Skipped where there is none.

use axum::{Router, extract::RawQuery, response::Html, routing::get};
use hub_browser::{BrowserError, Browsers, Step};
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

async fn site() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let shop = SHOP.replace("FRAME", &format!("http://localhost:{port}/frame"));
    let app = Router::new()
        .route("/", get(async move || Html(shop)))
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
    let browsers = Browsers::new(folder.path().join("browser"), false);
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
    let secret = Step::Type { into: number(text, "Password"), text: "x".into(), enter: false };
    let refused = tab.act(&[secret]).await.unwrap_err();
    assert!(refused.to_string().contains("only for the person"), "{refused}");

    // A new page, and back.
    tab.act(&[Step::Click(number(text, "New window"))]).await.unwrap();
    let about = tab.look().await.unwrap();
    assert!(about.text == "Since 1920" && about.notes.len() == 1, "{about:?}");
    tab.act(&[Step::Back]).await.unwrap();

    // A whole form.
    tab.act(&[
        Step::Type { into: number(text, "Your name"), text: "Åsa & Bo".into(), enter: false },
        Step::Choose { from: number(text, "Kind"), option: "green".into() },
        Step::Click(number(text, "Wrap it")),
        Step::Click(number(text, "Order]")),
    ])
    .await
    .unwrap();
    let done = tab.look().await.unwrap();
    assert_eq!(done.text, "Got who=%C3%85sa+%26+Bo&kind=Green&gift=on&secret=");
    assert!(matches!(tab.act(&[Step::Click(999)]).await, Err(BrowserError::Page(_))));
    drop(tab);
    browsers.stop().await;
}

#[tokio::test]
async fn devices_at_home_are_out_of_reach() {
    if !Browsers::is_there() {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let browsers = Browsers::new(folder.path().join("browser"), true);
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
