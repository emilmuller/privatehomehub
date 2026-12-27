//! The WebSockets of a browser.

use std::{cell::RefCell, io, rc::Rc, time::Duration};

use bytes::Bytes;
use futures::{FutureExt, StreamExt, channel::mpsc, future::BoxFuture};
use hub_tasks::{here, sleep};
use js_sys::{ArrayBuffer, Uint8Array};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{BinaryType, MessageEvent, WebSocket};

use crate::{
    Open, PATH, Socket,
    socket::{Hears, Says, socket},
};

/// A browser takes whatever it gets and keeps it until it can send it. More than this waits here instead.
const WAITING: u32 = 1 << 20;
const BETWEEN_LOOKS: Duration = Duration::from_millis(5);

/// Opens WebSockets to where the page comes from.
pub struct Page;

impl Open for Page {
    fn open(&self) -> BoxFuture<'_, io::Result<Socket>> {
        here(async {
            let origin = web_sys::window().and_then(|window| window.location().origin().ok());
            // `https` becomes `wss`, and `http` becomes `ws`.
            let origin = origin.and_then(|origin| origin.strip_prefix("http").map(|rest| format!("ws{rest}")));
            let address = origin.ok_or_else(|| io::Error::other("the page has no address"))? + PATH;
            let web_socket = WebSocket::new(&address).map_err(trouble)?;
            web_socket.set_binary_type(BinaryType::Arraybuffer);
            let (says, mut hears) = halves(web_socket);
            // The first one only says that it is open.
            hears.0.next().await.ok_or(io::ErrorKind::ConnectionRefused)?;
            Ok(socket(says, hears))
        })
        .boxed()
    }
}

fn trouble(error: JsValue) -> io::Error {
    io::Error::other(format!("{error:?}"))
}

/// Closes it when nobody has either half any more, and what it says after that leads nowhere.
struct Whole {
    web_socket: WebSocket,
    _message: Closure<dyn FnMut(MessageEvent)>,
    _open: Closure<dyn FnMut()>,
    _close: Closure<dyn FnMut()>,
}

impl Drop for Whole {
    fn drop(&mut self) {
        self.web_socket.set_onmessage(None);
        self.web_socket.set_onopen(None);
        self.web_socket.set_onclose(None);
        _ = self.web_socket.close();
    }
}

fn halves(web_socket: WebSocket) -> (ToHub, FromHub) {
    let (told, hears) = mpsc::unbounded();
    let told = Rc::new(RefCell::new(Some(told)));
    let tell = |told: &Rc<RefCell<Option<mpsc::UnboundedSender<Bytes>>>>| {
        let told = told.clone();
        move |message: Bytes| {
            if let Some(told) = told.borrow().as_ref() {
                _ = told.unbounded_send(message);
            }
        }
    };
    let (opened, came) = (tell(&told), tell(&told));
    let open = Closure::<dyn FnMut()>::new(move || opened(Bytes::new()));
    let message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
        if let Ok(buffer) = event.data().dyn_into::<ArrayBuffer>() {
            came(Uint8Array::new(&buffer).to_vec().into());
        }
    });
    let close = Closure::<dyn FnMut()>::new(move || drop(told.take()));
    web_socket.set_onopen(Some(open.as_ref().unchecked_ref()));
    web_socket.set_onmessage(Some(message.as_ref().unchecked_ref()));
    web_socket.set_onclose(Some(close.as_ref().unchecked_ref()));
    let whole = Whole { web_socket, _message: message, _open: open, _close: close };
    (ToHub(here(whole)), FromHub(hears))
}

struct ToHub(hub_tasks::Here<Whole>);

impl Says for ToHub {
    fn say(&mut self, message: Bytes) -> impl Future<Output = io::Result<()>> + Send {
        let web_socket = self.0.web_socket.clone();
        here(async move {
            web_socket.send_with_u8_array(&message).map_err(trouble)?;
            while web_socket.buffered_amount() > WAITING && web_socket.ready_state() == WebSocket::OPEN {
                sleep(BETWEEN_LOOKS).await;
            }
            match web_socket.ready_state() {
                WebSocket::OPEN => Ok(()),
                _ => Err(io::ErrorKind::ConnectionReset.into()),
            }
        })
    }

    async fn goodbye(self) {}
}

struct FromHub(mpsc::UnboundedReceiver<Bytes>);

impl Hears for FromHub {
    fn hear(&mut self) -> impl Future<Output = Option<Bytes>> + Send {
        self.0.next()
    }
}
