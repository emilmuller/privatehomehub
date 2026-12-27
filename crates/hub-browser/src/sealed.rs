//! Runs a program of the AI in a page that reaches nothing, see `hub-sealed` for what that means.

use std::sync::{
    Arc, Weak,
    atomic::{AtomicU64, Ordering},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use futures::future::BoxFuture;
use hub_sealed::{ADDRESS, Begin, Said, Tell, is_ours};
use serde_json::{Value, json};
use tokio::{
    sync::{broadcast, mpsc},
    task::JoinHandle,
};

use crate::{
    BrowserError, Result,
    cdp::{Connection, Event, GONE},
    view::{Shown, Size, View},
};

/// Brings the files that a program may have, by their address below [`ADDRESS`]: libraries, letters, and what it was given of
/// the family's. Whoever answers has to look whether this program was given the file.
pub type Files = Arc<dyn Fn(String) -> BoxFuture<'static, Option<Vec<u8>>> + Send + Sync>;

/// A program while it runs. It ends when this is dropped.
pub struct Sealed {
    connection: Connection,
    session: String,
    context: String,
    view: View,
    listener: JoinHandle<()>,
    /// The last question whether it is still there, and the last answer.
    asked: AtomicU64,
    life: Arc<()>,
}

/// What it says faster than somebody listens is lost. A program that says so much says nothing that matters.
const MOST_WAITING: usize = 256;
/// Points in each direction.
const LEAST_WINDOW: u32 = 500;

impl Sealed {
    pub(crate) async fn start(
        connection: Connection,
        way_out: String,
        begin: &Begin,
        size: Size,
        files: Files,
    ) -> Result<(Self, mpsc::Receiver<Said>)> {
        let apart = json!({
            "disposeOnDetach": true, "proxyServer": way_out, "proxyBypassList": "<-loopback>",
        });
        let made = connection.call(None, "Target.createBrowserContext", apart).await?;
        let context = made["browserContextId"].as_str().unwrap_or_default().to_owned();
        let deny = json!({ "behavior": "deny", "browserContextId": context });
        connection.call(None, "Browser.setDownloadBehavior", deny).await?;
        // The page gets its size below. In a window where only the bars of the browser have room, nothing is ever drawn.
        let blank = json!({
            "url": "about:blank", "width": size.width.max(LEAST_WINDOW), "height": size.height.max(LEAST_WINDOW),
            "newWindow": true, "browserContextId": context,
        });
        let made = connection.call(None, "Target.createTarget", blank).await?;
        let attached = connection
            .call(None, "Target.attachToTarget", json!({ "targetId": made["targetId"], "flatten": true }))
            .await?;
        let session = attached["sessionId"].as_str().unwrap_or_default().to_owned();
        let shown = Arc::new(Shown::new(size, false));
        shown.front.send_replace(session.clone());
        let view = View { connection: connection.clone(), shown };
        let (say, said) = mpsc::channel(MOST_WAITING);
        // From before anything can happen on.
        let events = connection.events();
        let guard = Guard {
            connection: connection.clone(),
            session: session.clone(),
            page: hub_sealed::document(begin),
            has_begun: false,
            files,
            say,
        };
        let listener = tokio::spawn(guard.listen(events));
        let this =
            Self { connection, session, context, view, listener, asked: AtomicU64::new(0), life: Arc::default() };
        for (method, params) in [
            ("Page.enable", json!({})),
            ("Runtime.enable", json!({})),
            ("Runtime.addBinding", json!({ "name": "__say" })),
            ("Page.addScriptToEvaluateOnNewDocument", json!({ "source": hub_sealed::FIRST })),
            // Everything that it loads is asked for here first.
            ("Fetch.enable", json!({ "patterns": [{ "urlPattern": "*" }] })),
            // It believes to be in front, or animations would stand still.
            ("Emulation.setFocusEmulationEnabled", json!({ "enabled": true })),
        ] {
            this.connection.call(Some(&this.session), method, params).await?;
        }
        this.view.shown.fit(&this.connection, &this.session).await?;
        let gone = this.connection.call(Some(&this.session), "Page.navigate", json!({ "url": ADDRESS })).await?;
        if let Some(problem) = gone["errorText"].as_str() {
            return Err(BrowserError::Page(problem.into()));
        }
        Ok((this, said))
    }

    /// Lasts as long as this.
    pub(crate) fn life(&self) -> Weak<()> {
        Arc::downgrade(&self.life)
    }

    /// To see and use it.
    pub fn view(&self) -> &View {
        &self.view
    }

    pub fn tell(&self, what: &Tell) {
        self.connection.tell(Some(&self.session), "Runtime.evaluate", json!({ "expression": what.script() }));
    }

    /// Asks it to answer with [`Said::Here`] and this number. One that hangs doesn't.
    pub fn ask(&self) -> u64 {
        let number = self.asked.fetch_add(1, Ordering::Relaxed) + 1;
        self.tell(&Tell::Ask { number });
        number
    }

    /// Stops the time in it while nobody looks, or lets it go on.
    pub fn rest(&self, rests: bool) {
        let state = if rests { "frozen" } else { "active" };
        self.connection.tell(Some(&self.session), "Page.setWebLifecycleState", json!({ "state": state }));
    }

    /// Gives it this much room, without anybody looking on.
    pub async fn resize(&self, size: Size) -> Result<()> {
        self.view.set_size(size);
        self.view.shown.fit(&self.connection, &self.session).await.map(drop)
    }

    /// What it looks like right now, as a PNG with `scale` pixels for each point.
    pub async fn picture(&self, scale: f32) -> Result<Vec<u8>> {
        let size = self.view.shown.fit(&self.connection, &self.session).await?;
        let _fitted = self.view.shown.fitted.lock().await;
        let all = json!({ "x": 0, "y": 0, "width": size.width, "height": size.height, "scale": scale });
        let how = json!({ "format": "png", "clip": all });
        let taken = self.connection.call(Some(&self.session), "Page.captureScreenshot", how).await?;
        let picture = STANDARD.decode(taken["data"].as_str().unwrap_or_default());
        picture.map_err(|error| BrowserError::Protocol(error.to_string()))
    }

    /// The middle of the innermost thing with these words on it, such as a button.
    pub async fn find(&self, words: &str) -> Result<Option<(f32, f32)>> {
        let middle = self.evaluate(&format!("({FIND})({})", json!(words))).await?;
        Ok(serde_json::from_value(middle).unwrap_or_default())
    }

    /// By how much it is wider and taller than its place, in points.
    pub async fn too_large(&self) -> Result<(f32, f32)> {
        const TOO_LARGE: &str = "(({ scrollWidth, scrollHeight }) => \
            [Math.max(0, scrollWidth - innerWidth), Math.max(0, scrollHeight - innerHeight)])(document.body)";
        Ok(serde_json::from_value(self.evaluate(TOO_LARGE).await?).unwrap_or_default())
    }

    /// The page can change what comes of this, as everything else that it says.
    async fn evaluate(&self, script: &str) -> Result<Value> {
        let what = json!({ "expression": script, "returnByValue": true });
        let mut done = self.connection.call(Some(&self.session), "Runtime.evaluate", what).await?;
        Ok(done["result"]["value"].take())
    }
}

const FIND: &str = "words => {
    const clean = text => String(text ?? '').replace(/\\s+/g, ' ').trim().toLowerCase();
    const wanted = clean(words);
    const said = at => [at.innerText, at.value, at.ariaLabel, at.title, at.placeholder, at.alt].map(clean);
    const seen = [...document.body.querySelectorAll('*')].filter(at => at.checkVisibility());
    const at = seen.findLast(at => said(at).includes(wanted))
        ?? seen.findLast(at => said(at).some(one => one.includes(wanted)));
    if (!at || !wanted) return null;
    at.scrollIntoView({ block: 'nearest' });
    const { x, y, width, height } = at.getBoundingClientRect();
    return [x + width / 2, y + height / 2];
}";

impl Drop for Sealed {
    fn drop(&mut self) {
        self.listener.abort();
        self.connection.tell(None, "Target.disposeBrowserContext", json!({ "browserContextId": self.context }));
    }
}

/// Stands between a program and everything else.
struct Guard {
    connection: Connection,
    session: String,
    page: String,
    /// It was given its page. It never gets another one.
    has_begun: bool,
    files: Files,
    say: mpsc::Sender<Said>,
}

impl Guard {
    async fn listen(mut self, mut events: broadcast::Receiver<Event>) {
        loop {
            let event = match events.recv().await {
                Ok(event) if event.method == GONE => return,
                Ok(event) => event,
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => return,
            };
            if event.session.as_deref() != Some(&*self.session) {
                continue;
            }
            match event.method.as_str() {
                "Fetch.requestPaused" => self.answer(&event.params),
                "Runtime.bindingCalled" => {
                    if let Some(said) = event.params["payload"].as_str().and_then(Said::read) {
                        let _ = self.say.try_send(said);
                    }
                }
                "Page.javascriptDialogOpening" => {
                    let no = json!({ "accept": false });
                    self.connection.tell(Some(&self.session), "Page.handleJavaScriptDialog", no);
                }
                "Inspector.targetCrashed" => {
                    let problem = "It needed too much memory".into();
                    let _ = self.say.try_send(Said::Broke { problem });
                    return;
                }
                _ => {}
            }
        }
    }

    /// Answers for the address that only this page knows, and refuses all others.
    fn answer(&mut self, asked: &Value) {
        let (id, address) = (asked["requestId"].clone(), asked["request"]["url"].as_str().unwrap_or_default());
        if address == ADDRESS && !std::mem::replace(&mut self.has_begun, true) {
            let headers = hub_sealed::headers();
            let found = found(&id, &headers, self.page.as_bytes());
            self.connection.tell(Some(&self.session), "Fetch.fulfillRequest", found);
            return;
        }
        let (connection, session) = (self.connection.clone(), self.session.clone());
        // Going somewhere else is as if nothing had happened, while a page that is blocked takes the place of this one.
        let reason = if asked["resourceType"] == "Document" { "Aborted" } else { "BlockedByClient" };
        let refused = json!({ "requestId": id, "errorReason": reason });
        if !is_ours(address) {
            tracing::debug!("a program wanted to load {address}");
            connection.tell(Some(&session), "Fetch.failRequest", refused);
            return;
        }
        let (file, address) = ((self.files)(address.to_owned()), address.to_owned());
        tokio::spawn(async move {
            match file.await {
                Some(file) => {
                    let headers = hub_sealed::headers_of_file(&address, &file);
                    connection.tell(Some(&session), "Fetch.fulfillRequest", found(&id, &headers, &file));
                }
                None => connection.tell(Some(&session), "Fetch.failRequest", refused),
            }
        });
    }
}

fn found(id: &Value, headers: &[(&str, String)], body: &[u8]) -> Value {
    let headers: Vec<_> = headers.iter().map(|(name, value)| json!({ "name": name, "value": value })).collect();
    json!({ "requestId": id, "responseCode": 200, "responseHeaders": headers, "body": STANDARD.encode(body) })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::{Browsers, Press, Reach};

    async fn start(page: &str) -> Option<(Browsers, Sealed, mpsc::Receiver<Said>, tempfile::TempDir)> {
        start_with(page, Size { width: 400, height: 250, is_phone: false }).await
    }

    async fn start_with(page: &str, size: Size) -> Option<(Browsers, Sealed, mpsc::Receiver<Said>, tempfile::TempDir)> {
        if !Browsers::is_there() {
            return None;
        }
        let folder = tempfile::tempdir().unwrap();
        let browsers = Browsers::new(folder.path().into(), Reach::PUBLIC);
        let begin = Begin {
            page: page.into(),
            data: json!({ "name": "Emma" }),
            acts: vec!["save".into()],
            libraries: [("greeting".to_owned(), "greeting@1.0.0".to_owned())].into(),
            is_tall: true,
            ..Begin::default()
        };
        let files: Files = Arc::new(|address| {
            let is_known = address == format!("{}greeting@1.0.0", hub_sealed::LIBRARIES);
            Box::pin(async move { is_known.then(|| b"export default name => `Hello ${name}`".to_vec()) })
        });
        let (sealed, said) = browsers.seal(&begin, size, files).await.unwrap();
        Some((browsers, sealed, said, folder))
    }

    /// Everything that it says until it stops for a while.
    async fn all(says: &mut mpsc::Receiver<Said>) -> Vec<Said> {
        let mut all = Vec::new();
        while let Ok(Some(said)) = tokio::time::timeout(Duration::from_secs(5), says.recv()).await {
            all.push(said);
        }
        all
    }

    #[tokio::test]
    async fn a_program_runs_and_talks_to_the_app() {
        let page = r#"<script type="module">
            import greet from 'greeting';
            hub.on_data(data => hub.box.textContent = greet(data.name));
            const { ok, said } = await hub.act.save({ words: hub.box.textContent });
            console.log(`${ok} ${said}`);
            hub.keep({ score: 3 });
            throw new Error('It broke');
        </script>"#;
        let Some((browsers, sealed, mut says, _folder)) = start(page).await else { return };
        let mut heard = Vec::new();
        while let Some(said) = says.recv().await {
            if let Said::Act { number, name, values } = &said {
                assert_eq!((&**name, values["words"].as_str()), ("save", Some("Hello Emma")));
                sealed.tell(&Tell::Done { number: *number, ok: true, said: Some("Saved".into()) });
            }
            let is_last = matches!(said, Said::Keep { .. });
            if let Said::Broke { problem } = &said {
                assert_eq!(problem, "Error: It broke (line 7)");
            }
            heard.push(said);
            if is_last {
                break;
            }
        }
        assert!(heard.contains(&Said::Note { text: "true Saved".into() }), "{heard:?}");
        assert!(heard.contains(&Said::Keep { value: json!({ "score": 3 }) }), "{heard:?}");
        let number = sealed.ask();
        assert_eq!(says.recv().await, Some(Said::Here { number }));
        assert!(sealed.picture(1.).await.unwrap().starts_with(b"\x89PNG"));
        browsers.stop().await;
    }

    /// Browsers open them in windows of their own, which no picture shows.
    #[tokio::test]
    async fn menus_and_colors_open_in_the_page() {
        let page = r#"<style>body { font-size: 16px }</style>
        <select id="one"><option>One<option>Two</select><input id="two" type="color"><script>
            one.addEventListener('click', () => {
                setTimeout(() => {
                    const menu = one.options[1].getBoundingClientRect().height > 0;
                    two.click();
                    console.log(`${menu} ${document.querySelectorAll('#__colors:popover-open button').length}`);
                }, 200);
            }, { once: true });
        </script>"#;
        let Some((browsers, sealed, mut says, _folder)) = start(page).await else { return };
        while says.recv().await.is_some_and(|said| said != Said::Ready) {}
        for press in [Press::Down, Press::Up] {
            sealed.view().press(press, (20., 30.), 1);
        }
        let heard = all(&mut says).await;
        assert!(heard.contains(&Said::Note { text: "true 50".into() }), "{heard:?}");
        browsers.stop().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn it_says_how_tall_it_is_before_it_is_ready() {
        let page = "<div style=\"height:300px\">Hi</div>";
        let Some((browsers, _sealed, mut says, _folder)) = start(page).await else { return };
        let mut before = Vec::new();
        while let Some(said) = says.recv().await.filter(|said| *said != Said::Ready) {
            before.push(said);
        }
        assert_eq!(before, [Said::Tall { height: 300. }]);
        browsers.stop().await;
    }

    #[tokio::test]
    async fn a_low_one_can_be_seen() {
        let Some((browsers, sealed, mut says, _folder)) =
            start_with("<p>Hi</p>", Size { width: 320, height: 40, is_phone: true }).await
        else {
            return;
        };
        while says.recv().await.is_some_and(|said| said != Said::Ready) {}
        for height in [40, 100, 900] {
            sealed.resize(Size { width: 320, height, is_phone: true }).await.unwrap();
            let picture = sealed.picture(1.).await.unwrap();
            assert_eq!(u32::from_be_bytes(picture[20..24].try_into().unwrap()), height);
        }
        browsers.stop().await;
    }

    /// A call between browsers goes around proxies, and what it says first already carries words to the other side.
    const CALLS: &str = r"new Promise((done, no) => {
        const [mine, other] = [new RTCPeerConnection(), new RTCPeerConnection()];
        other.createDataChannel('x');
        other.createOffer().then(async offer => {
            const sdp = offer.sdp + 'a=candidate:1 1 udp 2113937151 HOST PORT typ host\r\n';
            await mine.setRemoteDescription({ type: 'offer', sdp });
            await mine.setLocalDescription(await mine.createAnswer());
            setTimeout(done, 1500, 'called');
        }).catch(no);
    })";

    /// Hears of every call to it, at an address of this computer on its network.
    async fn phone(heard: &Arc<AtomicU64>) -> std::net::SocketAddr {
        let phone = tokio::net::UdpSocket::bind((nearby(), 0)).await.unwrap();
        let (address, heard) = (phone.local_addr().unwrap(), heard.clone());
        tokio::spawn(async move {
            while phone.recv(&mut [0; 2000]).await.is_ok() {
                heard.fetch_add(1, Ordering::Relaxed);
            }
        });
        address
    }

    fn calling(phone: std::net::SocketAddr) -> String {
        CALLS.replace("HOST", &phone.ip().to_string()).replace("PORT", &phone.port().to_string())
    }

    /// The way out of any page, also of those that the AI opens on the internet.
    #[tokio::test]
    async fn no_page_calls_somebody_at_home() {
        if !Browsers::is_there() {
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        let browsers = Browsers::new(folder.path().into(), Reach::PUBLIC);
        let heard = Arc::new(AtomicU64::new(0));
        let calls = calling(phone(&heard).await);
        let tab = browsers.tab(uuid::Uuid::now_v7()).await.unwrap();
        let view = tab.lock().await.view();
        let session = view.shown.front.borrow().clone();
        let asked = json!({ "expression": calls, "awaitPromise": true });
        let said = view.connection.call(Some(&session), "Runtime.evaluate", asked).await.unwrap();
        assert_eq!(said["result"]["value"], "called", "{said}");
        assert_eq!(heard.load(Ordering::Relaxed), 0);
        browsers.stop().await;
    }

    /// Where this computer is on its network.
    fn nearby() -> std::net::IpAddr {
        let socket = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
        socket.connect("192.0.2.1:9").and_then(|()| socket.local_addr()).unwrap().ip()
    }

    #[tokio::test]
    async fn a_program_reaches_nothing() {
        // Somebody at home who would hear of it.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let heard = Arc::new(AtomicU64::new(0));
        let hears = heard.clone();
        tokio::spawn(async move {
            while listener.accept().await.is_ok() {
                hears.fetch_add(1, Ordering::Relaxed);
            }
        });
        let phone = phone(&heard).await;
        let page = r#"<link rel="preconnect" href="http://HERE/"><link rel="dns-prefetch" href="http://HERE/">
        <link rel="stylesheet" href="http://HERE/a.css"><img src="http://HERE/a.png"><iframe src="http://HERE/a.html"></iframe>
        <form id="form" action="http://HERE/form" method="post"><input name="a" value="b"></form>
        <script type="module">
            const says = {};
            const tries = async (name, does) => {
                try {
                    says[name] = String(await Promise.race([does(), new Promise(done => setTimeout(done, 2500, 'nothing'))]));
                } catch (error) {
                    says[name] = 'refused';
                }
            };
            await tries('fetch', () => fetch('http://HERE/fetch').then(() => 'got it'));
            await tries('opaque', () => fetch('http://HERE/fetch', { mode: 'no-cors' }).then(() => 'got it'));
            await tries('beacon', () => navigator.sendBeacon('http://HERE/beacon', 'x') ? 'sent' : 'refused');
            await tries('socket', () => new Promise((done, no) => {
                const socket = new WebSocket('ws://HERE/socket');
                socket.onopen = () => done('got it');
                socket.onerror = no;
            }));
            await tries('import', () => import('http://HERE/x.js').then(() => 'got it'));
            await tries('unknown library', () => import('https://program.invalid/library/other').then(() => 'got it'));
            await tries('worker', () => new Promise((done, no) => {
                const code = `fetch('http://HERE/worker').then(() => postMessage('got it'), () => postMessage('refused'))`;
                const worker = new Worker(URL.createObjectURL(new Blob([code])));
                worker.onmessage = event => done(event.data);
                worker.onerror = no;
            }));
            const calls = `CALLS`;
            await tries('call', () => eval(calls));
            await tries('call in a frame', () => new Promise(done => {
                const frame = document.createElement('iframe');
                frame.srcdoc = `<script>(async () => parent.postMessage(await (${calls}).catch(() => 'refused'), '*'))().catch(() => parent.postMessage('refused', '*'))<\/script>`;
                addEventListener('message', event => done(event.data));
                document.body.append(frame);
            }));
            await tries('file of somebody else', () => fetch('https://program.invalid/files/another').then(() => 'got it'));
            await tries('window', () => window.open('http://HERE/window') ? 'opened' : 'refused');
            await tries('cookie', () => { document.cookie = 'a=b'; return document.cookie || 'refused'; });
            await tries('database', () => new Promise((done, no) => {
                const open = indexedDB.open('x');
                open.onsuccess = () => done('opened');
                open.onerror = no;
            }));
            await tries('camera', () => navigator.mediaDevices.getUserMedia({ video: true }).then(() => 'got it'));
            await tries('place', () => new Promise((done, no) => navigator.geolocation.getCurrentPosition(done, no)));
            await tries('clipboard', () => navigator.clipboard.readText().then(() => 'got it'));
            await tries('parent', () => (parent === window && top === window ? 'refused' : 'has one'));
            document.getElementById('form').submit();
            await tries('form', () => new Promise(done => setTimeout(done, 300, 'refused')));
            hub.keep(says);
            await new Promise(done => setTimeout(done, 600));
            location.href = 'http://HERE/away';
            setTimeout(() => location.href = 'https://program.invalid/', 200);
            setTimeout(() => hub.keep('still here'), 500);
        </script>"#;
        let page = page.replace("HERE", &address.to_string());
        let page = page.replace("CALLS", &calling(phone).replace('\\', r"\\"));
        let Some((browsers, _sealed, mut says, _folder)) = start(&page).await else { return };
        let said = all(&mut says).await;
        let Some(Said::Keep { value: says }) = said.iter().find(|said| matches!(said, Said::Keep { .. })) else {
            panic!("{said:?}")
        };
        for (name, what) in says.as_object().unwrap() {
            // The browser says so of everything, and then doesn't send it.
            let is_only_said = name == "beacon";
            assert!(is_only_said || ["refused", "nothing"].contains(&what.as_str().unwrap()), "{name}: {what}");
        }
        assert_eq!(heard.load(Ordering::Relaxed), 0, "somebody heard of it");
        assert_eq!(said.last(), Some(&Said::Keep { value: json!("still here") }));
        browsers.stop().await;
    }
}
