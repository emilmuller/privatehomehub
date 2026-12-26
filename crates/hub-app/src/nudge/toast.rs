//! The notifications of Windows. Each comes from the app that it belongs to, such as Messages, with its name and its icon.
//! So people find that app in the notification settings of Windows, too, and can let only some of them through while they
//! don't want to be disturbed.
//!
//! They stay in the list of Windows after the app has ended. So each keeps what it is about, and Windows starts the app
//! again for whoever clicks one, or answers in it.
//!
//! What Windows does for them can take a moment, so a thread of its own asks for it, one after the other.
#![allow(unsafe_code)]

use std::{
    collections::{BTreeSet, HashMap},
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io,
    path::PathBuf,
    slice,
    sync::mpsc::{Receiver, Sender, channel},
    thread,
};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use gpui_kit::SharedString;
use hub_client::protocol::notices::Thing;
use hub_ui::{Icon, IconPainter};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use windows::{
    Data::Xml::Dom::XmlDocument,
    UI::Notifications::{ToastNotification, ToastNotificationManager, ToastNotifier},
    Win32::{
        Foundation::{CLASS_E_NOAGGREGATION, E_INVALIDARG},
        System::Com::{
            CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED, CoInitializeEx, CoRegisterClassObject, CoRevokeClassObject,
            CoUninitialize, IClassFactory, IClassFactory_Impl, REGCLS_MULTIPLEUSE,
        },
        UI::Notifications::{
            INotificationActivationCallback, INotificationActivationCallback_Impl, NOTIFICATION_USER_INPUT_DATA,
        },
    },
    core::{BOOL, GUID, HSTRING, IUnknown, Interface, PCWSTR, Ref, Result, implement},
};
use windows_registry::CURRENT_USER;

use super::{Did, Line};
use crate::{QUIET, app_id_of};

/// The names of what somebody can do, for Windows.
const OPEN: &str = "open";
const PRESS: &str = "press";
const REPLY: &str = "reply";

/// Which app it comes from.
pub(super) struct From {
    /// The same as that of its windows and of its entry in the Start menu.
    pub id: String,
    pub name: SharedString,
    pub icon: Icon,
    pub painter: IconPainter,
}

/// What Windows keeps about one and gives back with a click.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Kept {
    pub tag: String,
    /// The key of the app that it comes from.
    pub app: Option<String>,
    pub thing: Option<Thing>,
}

/// How it comes up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Manner {
    Plain,
    Message,
    Mail,
    /// Stays until somebody has seen to it.
    Reminder,
    /// Also comes up while nobody wants to be disturbed, and nobody sleeps through it.
    Alarm,
}

pub(super) enum Button {
    Press(SharedString),
    /// A field to write an answer in, and a button that sends it.
    Reply,
}

pub(super) struct Toast {
    pub from: From,
    pub kept: Kept,
    /// Who may read it.
    pub whose: String,
    pub line: Line,
    pub manner: Manner,
    pub button: Option<Button>,
}

enum Order {
    Show(Box<Toast>),
    Dismiss(SharedString),
    /// Everything that these apps have in the list.
    Clear(BTreeSet<String>),
    /// The same, unless it is for this person.
    KeepOnly(BTreeSet<String>, String),
}

/// The thread that asks Windows. It ends when this is gone.
pub(super) struct Toasts(Sender<Order>);

impl Toasts {
    /// Also gives what people do with them.
    pub fn new() -> io::Result<(Self, UnboundedReceiver<(Kept, Did)>)> {
        let (order, orders) = channel();
        let (did, done) = unbounded();
        thread::Builder::new().name("notifications".into()).spawn(move || run(&orders, did))?;
        Ok((Self(order), done))
    }

    pub fn show(&self, toast: Toast) {
        self.ask(Order::Show(Box::new(toast)));
    }

    pub fn dismiss(&self, tag: SharedString) {
        self.ask(Order::Dismiss(tag));
    }

    pub fn clear(&self, apps: BTreeSet<String>) {
        self.ask(Order::Clear(apps));
    }

    pub fn keep_only(&self, apps: BTreeSet<String>, whose: String) {
        self.ask(Order::KeepOnly(apps, whose));
    }

    fn ask(&self, order: Order) {
        let _ = self.0.send(order);
    }
}

fn run(orders: &Receiver<Order>, did: UnboundedSender<(Kept, Did)>) {
    // SAFETY: this thread has not begun anything with COM yet, and ends it below.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let number = number();
    let listens = listen(&number, did);
    if let Err(error) = &listens {
        tracing::warn!(%error, "clicks on notifications lead nowhere");
    }
    let mut there = There { number, apps: HashMap::new(), up: HashMap::new() };
    while let Ok(order) = orders.recv() {
        let done = match order {
            Order::Show(toast) => there.show(*toast),
            Order::Dismiss(tag) => there.dismiss(&tag),
            Order::Clear(apps) => clear(&apps, None),
            Order::KeepOnly(apps, whose) => clear(&apps, Some(&whose)),
        };
        if let Err(error) = done {
            tracing::warn!(%error, "Windows does not show a notification, or does not take it away");
        }
    }
    drop(there);
    // SAFETY: both only end what this thread has begun, and everything else that was made is gone.
    unsafe {
        if let Ok(listens) = listens {
            let _ = CoRevokeClassObject(listens);
        }
        if com.is_ok() {
            CoUninitialize();
        }
    }
}

/// What this thread has shown.
struct There {
    number: GUID,
    apps: HashMap<String, ToastNotifier>,
    up: HashMap<String, (ToastNotifier, ToastNotification)>,
}

impl There {
    fn show(&mut self, toast: Toast) -> Result<()> {
        let app = match self.apps.get(&toast.from.id) {
            Some(app) => app.clone(),
            None => {
                if let Err(error) = introduce(&toast.from, &self.number) {
                    tracing::warn!(%error, app = toast.from.id, "notifications have no icon, or lead nowhere");
                }
                let app = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(&toast.from.id))?;
                self.apps.insert(toast.from.id.clone(), app.clone());
                app
            }
        };
        let document = XmlDocument::new()?;
        document.LoadXml(&HSTRING::from(written(&toast)))?;
        let new = ToastNotification::CreateToastNotification(&document)?;
        // It takes the place of the one before, also of one from before the app was closed.
        new.SetTag(&HSTRING::from(short(&toast.kept.tag)))?;
        new.SetGroup(&HSTRING::from(&toast.whose))?;
        // What is still new by then is told again.
        new.SetExpiresOnReboot(true)?;
        app.Show(&new)?;
        self.up.insert(toast.kept.tag, (app, new));
        Ok(())
    }

    fn dismiss(&mut self, tag: &str) -> Result<()> {
        self.up.remove(tag).map_or(Ok(()), |(app, toast)| app.Hide(&toast))
    }
}

/// Windows takes no more than 64 characters.
fn short(tag: &str) -> String {
    if tag.encode_utf16().count() <= 64 { tag.to_owned() } else { format!("{:x}", hash(tag)) }
}

fn hash(what: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    what.hash(&mut hasher);
    hasher.finish()
}

/// Takes away what these apps have in the list, also from before this one was started. Keeps what is for one person.
fn clear(apps: &BTreeSet<String>, but: Option<&str>) -> Result<()> {
    let list = ToastNotificationManager::History()?;
    for app in apps.iter().map(HSTRING::from) {
        let Some(but) = but else {
            list.ClearWithId(&app)?;
            continue;
        };
        // An app that has never shown anything has no list. All that is in one is for the same person.
        let mut toasts = list.GetHistoryWithId(&app).into_iter().flatten();
        if toasts.any(|toast| toast.Group().is_ok_and(|group| group != *but)) {
            list.ClearWithId(&app)?;
        }
    }
    Ok(())
}

/// The number by which Windows finds whoever listens for clicks. Copies of the app that are different apps have different
/// ones.
fn number() -> GUID {
    let id = app_id_of(None);
    GUID::from_u128(Uuid::from_u64_pair(hash(&id), hash((&id, "clicks"))).as_u128())
}

/// Lets Windows say what people do, for as long as nobody revokes what this gives.
fn listen(number: &GUID, did: UnboundedSender<(Kept, Did)>) -> Result<u32> {
    let maker: IClassFactory = Maker(did).into();
    // SAFETY: Windows counts who has it, and calls it on threads of its own.
    unsafe { CoRegisterClassObject(number, &maker, CLSCTX_LOCAL_SERVER, REGCLS_MULTIPLEUSE) }
}

#[implement(IClassFactory)]
struct Maker(UnboundedSender<(Kept, Did)>);

impl IClassFactory_Impl for Maker_Impl {
    fn CreateInstance(&self, outer: Ref<IUnknown>, what: *const GUID, made: *mut *mut core::ffi::c_void) -> Result<()> {
        if outer.is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let new: IUnknown = Ear(self.0.clone()).into();
        // SAFETY: Windows says what it wants and where to put it.
        unsafe { new.query(what, made).ok() }
    }

    fn LockServer(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
}

/// Hears what somebody does with one.
#[implement(INotificationActivationCallback)]
struct Ear(UnboundedSender<(Kept, Did)>);

impl INotificationActivationCallback_Impl for Ear_Impl {
    fn Activate(
        &self,
        _: &PCWSTR,
        how: &PCWSTR,
        fields: *const NOTIFICATION_USER_INPUT_DATA,
        count: u32,
    ) -> Result<()> {
        // SAFETY: these are texts with an end and as many fields as Windows says, and they stay for as long as this runs.
        let (how, words) = unsafe {
            let fields = if fields.is_null() { &[] } else { slice::from_raw_parts(fields, count as usize) };
            let words = fields.iter().find(|field| field.Key.to_string().is_ok_and(|key| key == REPLY));
            (how.to_string()?, words.map(|field| field.Value.to_string()).transpose()?)
        };
        let _ = self.0.unbounded_send(read(&how, words).ok_or(E_INVALIDARG)?);
        Ok(())
    }
}

/// What it says when somebody does this with it.
fn say(what: &str, kept: &Kept) -> String {
    format!("{what} {}", serde_json::to_string(kept).unwrap_or_default())
}

fn read(how: &str, words: Option<String>) -> Option<(Kept, Did)> {
    let (what, kept) = how.split_once(' ')?;
    let did = match what {
        PRESS => Did::Press,
        REPLY => Did::Reply(words.unwrap_or_default()),
        _ => Did::Open,
    };
    Some((serde_json::from_str(kept).ok()?, did))
}

/// Tells Windows what the app is called, what it looks like and whom to ask when somebody clicks. It knows the first two
/// of an installed app from the Start menu, but not of one that only runs.
fn introduce(from: &From, number: &GUID) -> io::Result<()> {
    let folder = crate::folder().ok_or_else(|| io::Error::other("this user has no folder for app data"))?.join("icons");
    let picture = from.painter.png(from.icon, 96).ok_or_else(|| io::Error::other("the icon cannot be painted"))?;
    let path: PathBuf = folder.join(format!("{}.png", from.icon.name()));
    fs::create_dir_all(&folder)?;
    fs::write(&path, picture)?;
    let number = format!("{{{number:?}}}");
    let start = format!("\"{}\" {QUIET}", std::env::current_exe()?.display());
    let tell = || {
        let about = CURRENT_USER.create(format!(r"Software\Classes\AppUserModelId\{}", from.id))?;
        about.set_string("DisplayName", from.name.as_ref())?;
        about.set_string("IconUri", path.to_string_lossy().as_ref())?;
        about.set_string("CustomActivator", &number)?;
        CURRENT_USER.create(format!(r"Software\Classes\CLSID\{number}\LocalServer32"))?.set_string("", &start)
    };
    tell().map_err(io::Error::other)
}

/// The notification in the words of Windows.
fn written(toast: &Toast) -> String {
    let attributes = match toast.manner {
        Manner::Reminder if toast.button.is_some() => r#" scenario="reminder""#,
        Manner::Alarm => r#" scenario="urgent" duration="long""#,
        _ => "",
    };
    let sound = match toast.manner {
        Manner::Plain => r#"src="ms-winsoundevent:Notification.Default""#,
        Manner::Message => r#"src="ms-winsoundevent:Notification.IM""#,
        Manner::Mail => r#"src="ms-winsoundevent:Notification.Mail""#,
        Manner::Reminder => r#"src="ms-winsoundevent:Notification.Reminder""#,
        Manner::Alarm => r#"src="ms-winsoundevent:Notification.Looping.Alarm" loop="true""#,
    };
    let [open, press, reply] = [OPEN, PRESS, REPLY].map(|what| safe(&say(what, &toast.kept)));
    let actions = match &toast.button {
        None => String::new(),
        Some(Button::Press(label)) => {
            format!(r#"<actions><action content="{}" arguments="{press}"/></actions>"#, safe(label))
        }
        Some(Button::Reply) => format!(
            r#"<actions><input id="{REPLY}" type="text" placeHolderContent="Reply"/><action content="Send" arguments="{reply}" hint-inputId="{REPLY}"/></actions>"#
        ),
    };
    let words = [&toast.line.title, &toast.line.words].map(|words| format!("<text>{}</text>", safe(words))).concat();
    format!(
        r#"<toast launch="{open}"{attributes}><visual><binding template="ToastGeneric">{words}</binding></visual>{actions}<audio {sound}/></toast>"#
    )
}

/// Words as they may stand in a document. Some characters may not be in one at all.
fn safe(words: &str) -> String {
    let mut safe = String::with_capacity(words.len());
    for letter in words.chars() {
        match letter {
            '&' => safe.push_str("&amp;"),
            '<' => safe.push_str("&lt;"),
            '>' => safe.push_str("&gt;"),
            '"' => safe.push_str("&quot;"),
            '\n' | '\t' => safe.push(letter),
            _ if letter.is_control() || matches!(letter, '\u{fffe}' | '\u{ffff}') => {}
            _ => safe.push(letter),
        }
    }
    safe
}

#[cfg(test)]
mod tests {
    use hub_client::protocol::notices::ThingKind;

    use super::*;

    #[test]
    fn windows_gives_back_what_it_keeps() {
        let thing = Some(Thing::new(ThingKind::Conversation, Uuid::from_u128(7)));
        let kept = Kept { tag: r#"chat-"7" <&>"#.into(), app: Some("messages".into()), thing };
        let words = Some("Yes, at six".to_owned());
        assert_eq!(read(&say(OPEN, &kept), None), Some((kept.clone(), Did::Open)));
        assert_eq!(read(&say(PRESS, &kept), None), Some((kept.clone(), Did::Press)));
        assert_eq!(read(&say(REPLY, &kept), words), Some((kept, Did::Reply("Yes, at six".into()))));
        assert_eq!(read("", None), None);
    }
}
