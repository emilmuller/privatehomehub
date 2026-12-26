//! The notifications of Windows. Each comes from the app that it belongs to, such as Messages, with its name and its icon.
//! So people find that app in the notification settings of Windows, too, and can let only some of them through while they
//! don't want to be disturbed.
//!
//! What Windows does for them can take a moment, so a thread of its own asks for it, one after the other.

use std::{
    collections::HashMap,
    fs, io,
    path::PathBuf,
    sync::mpsc::{Receiver, Sender, channel},
    thread,
};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use gpui_kit::SharedString;
use hub_ui::{Icon, IconPainter};
use windows::{
    Data::Xml::Dom::XmlDocument,
    Foundation::{IPropertyValue, TypedEventHandler},
    UI::Notifications::{ToastActivatedEventArgs, ToastNotification, ToastNotificationManager, ToastNotifier},
    Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize},
    core::{HSTRING, IInspectable, Interface, Result, h},
};

use super::Line;

/// The names of what somebody can do, for Windows.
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
    pub tag: SharedString,
    pub line: Line,
    pub manner: Manner,
    pub button: Option<Button>,
}

/// What somebody did with one.
pub(super) enum Did {
    Open,
    Press,
    Reply(String),
}

enum Order {
    Show(Box<Toast>),
    Dismiss(SharedString),
}

/// The thread that asks Windows. It ends when this is gone.
pub(super) struct Toasts(Sender<Order>);

impl Toasts {
    /// Also gives what people do with them.
    pub fn new() -> io::Result<(Self, UnboundedReceiver<(SharedString, Did)>)> {
        let (order, orders) = channel();
        let (did, done) = unbounded();
        thread::Builder::new().name("notifications".into()).spawn(move || run(&orders, did))?;
        Ok((Self(order), done))
    }

    pub fn show(&self, toast: Toast) {
        let _ = self.0.send(Order::Show(Box::new(toast)));
    }

    pub fn dismiss(&self, tag: SharedString) {
        let _ = self.0.send(Order::Dismiss(tag));
    }
}

fn run(orders: &Receiver<Order>, did: UnboundedSender<(SharedString, Did)>) {
    // SAFETY: this thread has not begun anything with COM yet, and ends it below.
    #[allow(unsafe_code)]
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let mut there = There { apps: HashMap::new(), up: HashMap::new(), did };
    while let Ok(order) = orders.recv() {
        let done = match order {
            Order::Show(toast) => there.show(*toast),
            Order::Dismiss(tag) => there.dismiss(&tag),
        };
        if let Err(error) = done {
            tracing::warn!(%error, "Windows does not show a notification, or does not take it away");
        }
    }
    drop(there);
    if com.is_ok() {
        // SAFETY: as often as it was begun, and everything that was made is gone.
        #[allow(unsafe_code)]
        unsafe {
            CoUninitialize();
        }
    }
}

/// What this thread has shown.
struct There {
    apps: HashMap<String, ToastNotifier>,
    up: HashMap<SharedString, (ToastNotifier, ToastNotification)>,
    did: UnboundedSender<(SharedString, Did)>,
}

impl There {
    fn show(&mut self, toast: Toast) -> Result<()> {
        let app = match self.apps.get(&toast.from.id) {
            Some(app) => app.clone(),
            None => {
                if let Err(error) = introduce(&toast.from) {
                    tracing::warn!(%error, app = toast.from.id, "notifications have no icon");
                }
                let app = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(&toast.from.id))?;
                self.apps.insert(toast.from.id.clone(), app.clone());
                app
            }
        };
        let document = XmlDocument::new()?;
        document.LoadXml(&HSTRING::from(written(&toast)))?;
        let new = ToastNotification::CreateToastNotification(&document)?;
        // It could not lead anywhere then.
        new.SetExpiresOnReboot(true)?;
        let (did, tag) = (self.did.clone(), toast.tag.clone());
        new.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, how| {
            let _ = did.unbounded_send((tag.clone(), how.as_ref().map_or(Did::Open, what)));
            Ok(())
        }))?;
        self.dismiss(&toast.tag)?;
        app.Show(&new)?;
        self.up.insert(toast.tag, (app, new));
        Ok(())
    }

    fn dismiss(&mut self, tag: &str) -> Result<()> {
        self.up.remove(tag).map_or(Ok(()), |(app, toast)| app.Hide(&toast))
    }
}

fn what(how: &IInspectable) -> Did {
    let find = || -> Result<Did> {
        let how: ToastActivatedEventArgs = how.cast()?;
        let pressed = how.Arguments()?;
        if pressed == PRESS {
            return Ok(Did::Press);
        }
        if pressed == REPLY {
            let words: IPropertyValue = how.UserInput()?.Lookup(h!("reply"))?.cast()?;
            return Ok(Did::Reply(words.GetString()?.to_string()));
        }
        Ok(Did::Open)
    };
    find().unwrap_or(Did::Open)
}

/// Tells Windows what the app is called and what it looks like. It knows that of an installed app from the Start menu, but
/// not of one that only runs.
fn introduce(from: &From) -> io::Result<()> {
    let folder = crate::folder().ok_or_else(|| io::Error::other("this user has no folder for app data"))?.join("icons");
    let picture = from.painter.png(from.icon, 96).ok_or_else(|| io::Error::other("the icon cannot be painted"))?;
    let path: PathBuf = folder.join(format!("{}.png", from.icon.name()));
    fs::create_dir_all(&folder)?;
    fs::write(&path, picture)?;
    let about = windows_registry::CURRENT_USER.create(format!(r"Software\Classes\AppUserModelId\{}", from.id));
    about
        .and_then(|about| {
            about.set_string("DisplayName", from.name.as_ref())?;
            about.set_string("IconUri", path.to_string_lossy().as_ref())
        })
        .map_err(io::Error::other)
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
    let actions = match &toast.button {
        None => String::new(),
        Some(Button::Press(label)) => {
            format!(r#"<actions><action content="{}" arguments="{PRESS}"/></actions>"#, safe(label))
        }
        Some(Button::Reply) => format!(
            r#"<actions><input id="{REPLY}" type="text" placeHolderContent="Reply"/><action content="Send" arguments="{REPLY}" hint-inputId="{REPLY}"/></actions>"#
        ),
    };
    let words = [&toast.line.title, &toast.line.words].map(|words| format!("<text>{}</text>", safe(words))).concat();
    format!(
        r#"<toast{attributes}><visual><binding template="ToastGeneric">{words}</binding></visual>{actions}<audio {sound}/></toast>"#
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
