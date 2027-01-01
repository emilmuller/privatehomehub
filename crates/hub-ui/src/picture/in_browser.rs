//! Pictures that the browser reads, with `pictures.js` of the page. It does that faster than the app could, knows more
//! kinds of them, and the page goes on meanwhile.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    sync::Arc,
};

use futures::channel::oneshot;
use gpui_kit::RenderImage;
use image::RgbaImage;
use js_sys::{Array, ArrayBuffer, Object, Reflect, Uint8Array};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{Event, MessageEvent, Worker};

use crate::{live::Sharp, moving::ReadPicture};

/// Who waits for which answer.
type Waiting = Rc<RefCell<HashMap<u32, Hears>>>;
type Hears = Box<dyn FnOnce(&JsValue)>;

/// The other thread.
struct Reader {
    worker: Worker,
    waiting: Waiting,
    last: Cell<u32>,
    _hears: [Closure<dyn FnMut(Event)>; 2],
}

thread_local! {
    /// None if this browser has no use for it.
    static READER: Option<Reader> = Reader::new()
        .inspect_err(|error| tracing::warn!(?error, "the app reads pictures itself"))
        .ok();
}

/// Reads the file of a picture. None if the browser can't.
pub fn read_file(file: &[u8]) -> oneshot::Receiver<Option<Arc<RenderImage>>> {
    ask(&Uint8Array::from(file).buffer(), None, |answer| {
        let pixels = Uint8Array::new(&get(answer, "buffer")?).to_vec();
        RgbaImage::from_raw(number(answer, "width")?, number(answer, "height")?, pixels).map(super::blue_first)
    })
}

/// Gets a picture that the hub has beside the page, for this many pixels of the screen. The browser keeps it.
pub fn fetch(from: &str, fill: (u32, u32)) -> oneshot::Receiver<Option<Sharp<ReadPicture>>> {
    ask(&from.into(), Some(fill), |answer| {
        let seen = Array::from(&get(answer, "seen")?);
        let part = std::array::from_fn(|at| seen.get(at as u32).as_f64().unwrap_or_default() as f32);
        Some(Sharp { picture: get(answer, "picture")?.dyn_into().ok()?, part })
    })
}

/// Whoever waits for something that never comes hears that at once.
fn ask<T: 'static>(
    from: &JsValue,
    fill: Option<(u32, u32)>,
    read: impl FnOnce(&JsValue) -> Option<T> + 'static,
) -> oneshot::Receiver<Option<T>> {
    let (tell, told) = oneshot::channel();
    // Whoever wanted it may be gone by then.
    let hears: Hears = Box::new(move |answer| _ = tell.send(read(answer)));
    READER.with(|reader| _ = reader.as_ref().map(|reader| reader.ask(from, fill, hears)));
    told
}

impl Reader {
    fn new() -> Result<Self, JsValue> {
        let worker = Worker::new("pictures.js")?;
        let waiting = Waiting::default();
        let answers = waiting.clone();
        let answered = Closure::<dyn FnMut(Event)>::new(move |event: Event| {
            let answer = event.unchecked_into::<MessageEvent>().data();
            if let Some(error) = get(&answer, "error") {
                tracing::debug!(?error, "the browser can't read a picture");
            }
            let hears = number(&answer, "id").and_then(|id| answers.borrow_mut().remove(&id));
            if let Some(hears) = hears {
                hears(&answer);
            }
        });
        // The hub is older than the page, or something keeps the browser from starting it.
        let unanswered = waiting.clone();
        let broke = Closure::<dyn FnMut(Event)>::new(move |_| unanswered.borrow_mut().clear());
        worker.set_onmessage(Some(answered.as_ref().unchecked_ref()));
        worker.set_onerror(Some(broke.as_ref().unchecked_ref()));
        Ok(Self { worker, waiting, last: Cell::default(), _hears: [answered, broke] })
    }

    fn ask(&self, from: &JsValue, fill: Option<(u32, u32)>, hears: Hears) {
        let id = self.last.get().wrapping_add(1);
        self.last.set(id);
        let asks = Object::new();
        let fill = fill.map_or(JsValue::NULL, |(wide, high)| Array::of2(&wide.into(), &high.into()).into());
        for (name, value) in [("id", &id.into()), ("from", from), ("fill", &fill)] {
            _ = Reflect::set(&asks, &name.into(), value);
        }
        // The file goes there as it is, instead of a copy of it.
        let goes = Array::new();
        if from.is_instance_of::<ArrayBuffer>() {
            goes.push(from);
        }
        if self.worker.post_message_with_transfer(&asks, &goes).is_ok() {
            self.waiting.borrow_mut().insert(id, hears);
        }
    }
}

fn get(answer: &JsValue, name: &str) -> Option<JsValue> {
    Reflect::get(answer, &name.into()).ok().filter(|value| !value.is_undefined())
}

fn number(answer: &JsValue, name: &str) -> Option<u32> {
    get(answer, name)?.as_f64().map(|number| number as u32)
}
