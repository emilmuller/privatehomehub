//! The ways in which people sign in around the world, each on a made-up website. The first time they do it themselves, and
//! the next time the hub does what it can. Skipped where there is no browser.

mod pretend;

use axum::response::Html;
use hub_browser::{Browsers, Does, Progress, WayIn};
use pretend::{Asked, Person, World, sites};

/// The digits on the pad of a bank, which are in another place each time.
const PADS: [&str; 2] = ["1234567890", "5092843716"];

/// Every line stands where a test can press it, see [`Person::press`].
fn lines(html: &[&str]) -> String {
    let line = |(at, html): (usize, &&str)| format!("<div class=line style='top:{}px'>{html}</div>", 20 + 50 * at);
    html.iter().enumerate().map(line).collect()
}

fn to(place: &str) -> String {
    format!("<script>location.href = '{place}'</script>")
}

/// What the made-up websites show. `site` is the first word of the host, and `id-` before it is where people prove who
/// they are.
fn page(asked: &Asked, world: &World) -> Html<String> {
    let port = asked.port;
    let (site, path) = (asked.site.as_str(), asked.path.as_str());
    let form = |to: &str, inside: &[&str]| format!("<form action='{to}'>{}</form>", lines(inside));
    let is_right = |name: &str, value: &str| asked.query.contains(&format!("{name}={value}"));
    // Whatever waits asks again and again, as real ones do.
    let waits = |then: &str| {
        format!(
            "<script>(async () => {{ while (await (await fetch('/approved')).text() !== 'yes') \
             await new Promise(done => setTimeout(done, 100)); {then} }})()</script>"
        )
    };
    let html = match (site, path) {
        (_, "/in") => {
            world.enter(site);
            to("/")
        }
        (site, "/") if world.is_in(site) => lines(&["<b>Your account</b>", "<a href=/letters>Letters</a>"]),

        // A name and a password on one page, as on most websites.
        ("password", "/") => form(
            "/check",
            &[
                "<label>Email <input name=who type=email></label>",
                "<label>Password <input name=word type=password></label>",
                "<label><input name=keep type=checkbox> Keep me signed in</label>",
                "<button>Sign in</button>",
            ],
        ),
        ("password", "/check") if is_right("who", "bob%40home.example") && is_right("word", "tea") => to("/in"),

        // One thing after the other, in a language that nobody here has thought of. The code comes by text message, and
        // nothing on the page says so to a program.
        ("codes", "/") => form("/word", &["<label>የደንበኛ ቁጥር <input name=who></label>", "<button>ቀጥል</button>"]),
        ("codes", "/word") if is_right("who", "4711") => {
            form("/code", &["<label>የይለፍ ቃል <input name=word type=password></label>", "<button>ቀጥል</button>"])
        }
        ("codes", "/code") if is_right("word", "tea") => {
            form("/check", &["<label>ከመልእክቱ <input name=x7></label>", "<button>ግባ</button>"])
        }
        ("codes", "/check") if is_right("x7", &world.code()) => to("/in"),

        // Banks that let people press their code on the page, with the digits in another place each time.
        ("pad", "/") => {
            let digits = PADS[world.visits(site) % 2];
            let keys: String = digits.chars().map(|digit| format!("<button type=button>{digit}</button>")).collect();
            let pad = format!("<span id=pad>{keys}</span>");
            let more = "<script>pad.onclick = event => { if (event.target !== pad) word.value += event.target.innerText; }</script>";
            let word = "<input name=word id=word type=hidden>";
            format!(
                "{}{more}",
                form(
                    "/check",
                    &["<label>Identifiant <input name=who></label>", &pad, "<button>Valider</button>", word,]
                )
            )
        }
        ("pad", "/check") if is_right("who", "0123456789") && is_right("word", "2580") => to("/in"),

        // “Continue with …” opens a window of its own, which closes when it is done.
        ("window", "/") => format!(
            "{}<script>const ask = () => open('http://id-window.localhost:{port}/', '', 'width=500,height=600'); \
             onmessage = () => location.href = '/in';</script>",
            lines(&["<button onclick=ask()>Continue with ID</button>", "<button>Continue with email</button>"])
        ),
        ("id-window", "/") => lines(&["<b>Choose an account</b>", "<a href=/wait>Bob Berg<br>bob@home.example</a>"]),
        ("id-window", "/wait") => {
            let done = waits("opener.postMessage('in', '*'); close();");
            format!("{}{done}", lines(&["<p>Tap 42 in your app</p>"]))
        }

        // The one who proves who they are still knows them, and asks for nothing.
        ("known", "/") => lines(&[&format!("<a href='http://id-known.localhost:{port}/'>Continue with ID</a>")]),
        ("id-known", "/") if world.code().is_empty() => to(&format!("http://known.localhost:{port}/in")),
        // Sometimes the other website wants to know again, and sends something to their phone.
        ("id-known", "/") => form(
            &format!("http://sms-known.localhost:{port}/"),
            &["<label>Name <input name=who></label>", "<button>Send request</button>"],
        ),
        ("sms-known", "/") => to(&format!("http://known.localhost:{port}/in")),

        // A country where people choose their bank first, and scan what is on the screen.
        ("banks", "/") => form(
            "/bank",
            &[
                "<label>البنك <select name=bank><option>—<option>بنك الشمال<option>بنك الجنوب</select></label>",
                "<button>متابعة</button>",
            ],
        ),
        ("banks", "/bank") => {
            let done = waits("location.href = '/in';");
            let code = "<canvas id=code width=120 height=120></canvas><script>setInterval(() => { const on = \
                        code.getContext('2d'); on.fillStyle = Math.random() > .5 ? 'black' : 'white'; \
                        on.fillRect(Math.random() * 120, Math.random() * 120, 9, 9); }, 200)</script>";
            format!("{}{done}", lines(&["<p>امسح الرمز</p>", code]))
        }

        // A link by email, which only works where they have asked for it.
        ("link", "/") => form("/sent", &["<label>Email <input name=who></label>", "<button>Send link</button>"]),
        ("link", "/sent") => lines(&["<p>Check your email</p>"]),

        // Something in between makes sure that nobody is a machine.
        ("robots", "/") => format!(
            "{}<iframe src='http://captcha.localhost:{port}/'></iframe><script>onmessage = () => go.disabled = \
             false;</script>",
            form("/check", &["<label>Name <input name=who></label>", "<button id=go disabled>Sign in</button>"])
        ),
        ("captcha", "/") => {
            lines(&["<label><input type=checkbox onclick=\"parent.postMessage('fine', '*')\">I'm not a robot</label>"])
        }
        ("robots", "/check") => to("/in"),

        // A passkey, or a password for those who have none here.
        ("passkey", "/") => {
            let ask = "<script>const ask = () => navigator.credentials.get({ publicKey: { challenge: new \
                       Uint8Array([1, 2, 3]), rpId: 'passkey.localhost', timeout: 60000 } }).then(its => { \
                       const said = JSON.parse(new TextDecoder().decode(its.response.clientDataJSON)); \
                       const who = new TextDecoder().decode(its.response.userHandle); \
                       if (its instanceof PublicKeyCredential && said.challenge === 'AQID' && said.origin === \
                       location.origin && who === 'bob' && its.response.signature.byteLength > 60 && \
                       its.toJSON().id === its.id) location.href = '/in'; }, () => { other.hidden = false; });\
                       </script>";
            let other = "<a id=other href=/other hidden>Use another way</a>";
            format!("{}{ask}", lines(&["<button onclick=ask()>Use a passkey</button>", other]))
        }
        ("passkey", "/other") => to("/in"),
        _ => format!("<b>Something is wrong at {site}{path}?{}</b>", asked.query),
    };
    Html(html)
}

fn steps(way: &WayIn) -> Vec<(&str, &Does)> {
    way.steps.iter().map(|turn| (turn.name.as_str(), &turn.does)).collect()
}

fn fill(text: &str) -> Does {
    Does::Fill(text.into())
}

use Does::{Press, Theirs};

macro_rules! needs_a_browser {
    () => {
        if !Browsers::is_there() {
            return;
        }
    };
}

#[tokio::test]
async fn a_name_and_a_password() {
    needs_a_browser!();
    let all = sites("password", page).await;
    let sign_in = async |person: &Person| {
        person.write(1, "tea").await;
        person.enter().await;
    };
    let person = all.first().await;
    person.write(0, "bob@home.example").await;
    sign_in(&person).await;
    let way = all.done(person).await;
    assert_eq!(steps(&way), [("Email", &fill("bob@home.example")), ("Password", &Theirs), ("Password", &Does::Enter)]);

    let person = all.again(&way).await;
    person.sees(Progress::Theirs).await;
    sign_in(&person).await;
    person.sees(Progress::Done).await;
    assert_eq!(all.done(person).await, way);
}

#[tokio::test]
async fn something_to_tick_before_the_button() {
    needs_a_browser!();
    let all = sites("password", page).await;
    let person = all.first().await;
    person.write(0, "bob@home.example").await;
    person.write(1, "tea").await;
    person.press(2).await;
    person.press(3).await;
    let way = all.done(person).await;
    let [email, password] = [("Email", &fill("bob@home.example")), ("Password", &Theirs)];
    assert_eq!(steps(&way), [email, password, ("Keep me signed in", &Press), ("Sign in", &Press)]);
}

#[tokio::test]
async fn a_code_that_no_page_calls_one() {
    needs_a_browser!();
    let all = sites("codes", page).await;
    let person = all.first().await;
    person.write(0, "4711").await;
    person.press(1).await;
    person.write(0, "tea").await;
    person.press(1).await;
    all.world.set_code("482913");
    person.write(0, "482913").await;
    person.press(1).await;
    let way = all.done(person).await;
    let [next, go] = [("ቀጥል", &Press), ("ግባ", &Press)];
    let number = fill("4711");
    assert_eq!(steps(&way), [("የደንበኛ ቁጥር", &number), next, ("የይለፍ ቃል", &Theirs), next, ("ከመልእክቱ", &Theirs), go,]);

    let person = all.again(&way).await;
    person.sees(Progress::Theirs).await;
    person.write(0, "tea").await;
    person.press(1).await;
    all.world.set_code("771204");
    person.sees(Progress::Theirs).await;
    person.write(0, "771204").await;
    person.press(1).await;
    person.sees(Progress::Done).await;
    assert_eq!(all.done(person).await, way);
}

async fn enter_on_pad(world: &World, person: &Person) {
    let pad = PADS[world.visits("pad") % 2];
    for digit in "2580".chars() {
        person.press_small(1, pad.find(digit).unwrap()).await;
    }
}

#[tokio::test]
async fn a_code_that_is_pressed_on_the_page() {
    needs_a_browser!();
    let all = sites("pad", page).await;
    let person = all.first().await;
    person.write(0, "0123456789").await;
    enter_on_pad(&all.world, &person).await;
    person.press(2).await;
    let way = all.done(person).await;
    assert_eq!(steps(&way), [("Identifiant", &fill("0123456789")), ("", &Theirs), ("Valider", &Press)]);

    let person = all.again(&way).await;
    person.sees(Progress::Theirs).await;
    enter_on_pad(&all.world, &person).await;
    person.press(2).await;
    person.sees(Progress::Done).await;
    assert_eq!(all.done(person).await, way);
}

#[tokio::test]
async fn a_window_of_its_own() {
    needs_a_browser!();
    let all = sites("window", page).await;
    let person = all.first().await;
    person.press(0).await;
    person.press(1).await;
    all.world.approve(true);
    person.settles().await;
    let way = all.done(person).await;
    assert_eq!(steps(&way), [("Continue with ID", &Press), ("Bob Berg bob@home.example", &Press)]);
    assert_eq!(way.through(&["window.localhost".into()]), ["id-window.localhost"]);

    all.world.approve(false);
    let person = all.again(&way).await;
    person.sees(Progress::Waits).await;
    all.world.approve(true);
    person.sees(Progress::Done).await;
    assert_eq!(all.done(person).await, way);
}

#[tokio::test]
async fn nothing_is_asked_where_they_are_still_known() {
    needs_a_browser!();
    let all = sites("known", page).await;
    let person = all.first().await;
    person.press(0).await;
    let way = all.done(person).await;
    let person = all.again(&way).await;
    let before = person.sees(Progress::Done).await;
    assert!(before.iter().all(|before| *before == Progress::Goes), "{before:?}");
}

#[tokio::test]
async fn what_they_do_counts_before_the_hub_looks_again() {
    needs_a_browser!();
    let all = sites("known", page).await;
    let way = all.first().await.is_in_at_once(0).await;
    assert_eq!(steps(&way), [("Continue with ID", &Press)]);
}

#[tokio::test]
async fn without_them_the_hub_only_does_what_was_enough_the_last_time() {
    needs_a_browser!();
    let all = sites("known", page).await;
    all.world.set_code("asks");
    let person = all.first().await;
    person.press(0).await;
    person.write(0, "bob").await;
    person.press(1).await;
    let way = all.done(person).await;
    assert_eq!((way.steps.len(), all.world.visits("sms-known"), way.goes_without_them()), (3, 1, false));

    // The other website still knows them, so nothing is left for them to do.
    all.world.set_code("");
    let person = all.again(&way).await;
    person.sees(Progress::Done).await;
    let way = all.done(person).await;
    assert!(way.goes_without_them() && way.steps.len() == 3, "{way:?}");
    let nobody = all.alone(&way).await;
    nobody.sees(Progress::Done).await;
    let way = all.done(nobody).await;
    assert!(way.goes_without_them() && way.steps.len() == 3, "{way:?}");

    // It could do all of this, but then their phone would ring and they wouldn't know why.
    all.world.set_code("asks");
    let nobody = all.alone(&way).await;
    nobody.sees(Progress::Theirs).await;
    assert_eq!(all.world.visits("sms-known"), 1);
    nobody.leaves().await;
    let way = way.needs_them(None);
    assert!(!way.goes_without_them());
    let person = all.again(&way).await;
    person.sees(Progress::Done).await;
    assert_eq!(all.world.visits("sms-known"), 2);
}

#[tokio::test]
async fn a_bank_from_a_list_and_a_code_to_scan() {
    needs_a_browser!();
    let all = sites("banks", page).await;
    let person = all.first().await;
    person.choose(0, 2).await;
    person.press(1).await;
    all.world.approve(true);
    person.settles().await;
    let way = all.done(person).await;
    assert_eq!(steps(&way), [("البنك", &Does::Choose("بنك الجنوب".into())), ("متابعة", &Press)]);

    all.world.approve(false);
    let person = all.again(&way).await;
    person.sees(Progress::Waits).await;
    all.world.approve(true);
    person.sees(Progress::Done).await;
}

#[tokio::test]
async fn a_link_by_email() {
    needs_a_browser!();
    let all = sites("link", page).await;
    let person = all.first().await;
    person.write(0, "bob@home.example").await;
    person.press(1).await;
    person.open(&all.address("/in")).await;
    let way = all.done(person).await;
    assert_eq!(steps(&way), [("Email", &fill("bob@home.example")), ("Send link", &Press)]);

    let person = all.again(&way).await;
    person.sees(Progress::Waits).await;
    person.open(&all.address("/in")).await;
    person.sees(Progress::Done).await;
}

#[tokio::test]
async fn nobody_says_for_them_that_they_are_no_robot() {
    needs_a_browser!();
    let all = sites("robots", page).await;
    let person = all.first().await;
    person.write(0, "bob").await;
    person.press_in_frame(0).await;
    person.press(1).await;
    let way = all.done(person).await;
    assert_eq!(steps(&way), [("Name", &fill("bob")), ("", &Theirs), ("Sign in", &Press)]);
    assert!(way.through(&["robots.localhost".into()]).is_empty());

    let person = all.again(&way).await;
    person.sees(Progress::Theirs).await;
    person.press_in_frame(0).await;
    person.press(1).await;
    person.sees(Progress::Done).await;
}

#[tokio::test]
async fn a_passkey_that_is_not_here_keeps_nobody_waiting() {
    needs_a_browser!();
    let all = sites("passkey", page).await;
    let person = all.first().await;
    person.press(0).await;
    person.press(1).await;
    let way = all.done(person).await;
    assert_eq!(steps(&way).last(), Some(&("Use another way", &Press)));
}

#[tokio::test]
async fn a_passkey_from_the_device_in_front_of_them() {
    needs_a_browser!();
    let all = sites("passkey", page).await.with_passkey();
    let person = all.first().await;
    person.press(0).await;
    let way = all.done(person).await;
    assert_eq!(steps(&way), [("Use a passkey", &Press), ("", &Theirs)]);
    assert!(way.asks_only_for_passkey());

    let person = all.again(&way).await;
    person.sees(Progress::Done).await;
    assert_eq!(all.done(person).await, way);
}
