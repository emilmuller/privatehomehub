use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    rc::Rc,
};

use futures::channel::oneshot;
use hub_tasks::here;
use js_sys::{Array, Uint8Array};
use wasm_bindgen::{JsCast, JsValue, prelude::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Blob, Document, File, HtmlAnchorElement, HtmlInputElement, Url};

thread_local! {
    /// What somebody has picked and what the page has written, for as long as the page is open.
    static HERE: RefCell<HashMap<PathBuf, Blob>> = RefCell::default();
    static NEXT: Cell<u32> = const { Cell::new(0) };
}

const DOWNLOADS: &str = "/downloads";

/// Lets somebody pick files whose names end like that, or any without `endings`. It has to be called while the browser
/// still handles their click, or it opens nothing.
pub fn pick(several: bool, endings: &[&str]) -> impl Future<Output = Vec<PathBuf>> + use<> {
    let asked = ask(several, endings);
    async move {
        let Ok(answer) = asked else { return Vec::new() };
        answer.await.unwrap_or_default().into_iter().map(keep).collect()
    }
}

fn ask(several: bool, endings: &[&str]) -> Result<oneshot::Receiver<Vec<File>>, JsValue> {
    let input: HtmlInputElement = document()?.create_element("input")?.unchecked_into();
    input.set_type("file");
    input.set_multiple(several);
    input.set_accept(&endings.iter().map(|ending| format!(".{ending}")).collect::<Vec<_>>().join(","));
    let (sender, answer) = oneshot::channel();
    // It stays until there is an answer, which is one of the two.
    let answers: Rc<RefCell<Option<Closure<dyn FnMut()>>>> = Rc::default();
    let hears = Closure::new({
        let (input, answers, mut sender) = (input.clone(), answers.clone(), Some(sender));
        move || {
            let files =
                input.files().into_iter().flat_map(|files| (0..files.length()).filter_map(move |at| files.get(at)));
            if let Some(sender) = sender.take() {
                let _ = sender.send(files.collect());
            }
            // Not while it runs.
            let answers = answers.clone();
            wasm_bindgen_futures::spawn_local(async move { drop(answers.take()) });
        }
    });
    for event in ["change", "cancel"] {
        input.add_event_listener_with_callback(event, hears.as_ref().unchecked_ref())?;
    }
    answers.replace(Some(hears));
    input.click();
    Ok(answer)
}

fn document() -> Result<Document, JsValue> {
    web_sys::window().and_then(|window| window.document()).ok_or(JsValue::NULL)
}

fn next() -> u32 {
    NEXT.replace(NEXT.get() + 1)
}

fn keep(file: File) -> PathBuf {
    let path = Path::new("/picked").join(next().to_string()).join(file.name());
    HERE.with_borrow_mut(|here| here.insert(path.clone(), file.into()));
    path
}

/// Where [`write`] saves something as a download.
pub fn to_downloads(name: &str) -> PathBuf {
    Path::new(DOWNLOADS).join(name)
}

fn failed(error: JsValue) -> io::Error {
    io::Error::other(format!("{error:?}"))
}

fn at(path: &Path) -> io::Result<Blob> {
    HERE.with_borrow(|here| here.get(path).cloned()).ok_or(ErrorKind::NotFound.into())
}

/// Where files are that nobody needs for long.
pub fn for_now() -> PathBuf {
    "/for-now".into()
}

/// Folders are only the beginnings of paths.
pub async fn create_dir_all(_: impl AsRef<Path>) -> io::Result<()> {
    Ok(())
}

/// Removes a folder with everything in it.
pub fn forget(folder: impl AsRef<Path>) {
    HERE.with_borrow_mut(|here| here.retain(|path, _| !path.starts_with(&folder)));
}

/// A folder for as long as this is there.
pub struct Passing(PathBuf);

impl Passing {
    pub fn new() -> io::Result<Self> {
        Ok(Self(for_now().join(next().to_string())))
    }

    /// Where a file of this name goes.
    pub fn join(&self, name: impl AsRef<Path>) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Passing {
    fn drop(&mut self) {
        forget(&self.0);
    }
}

pub async fn size(path: impl AsRef<Path>) -> io::Result<u64> {
    Ok(at(path.as_ref())?.size() as u64)
}

pub fn read(path: impl AsRef<Path>) -> impl Future<Output = io::Result<Vec<u8>>> + Send {
    let file = at(path.as_ref());
    here(async move {
        let file = file?;
        let content = JsFuture::from(file.array_buffer()).await.map_err(failed)?;
        Ok(Uint8Array::new(&content).to_vec())
    })
}

/// Keeps a file, or hands it to the browser if it belongs [`to_downloads`].
pub async fn write(path: impl AsRef<Path>, content: impl AsRef<[u8]>) -> io::Result<()> {
    let path = path.as_ref();
    let pieces = Array::of1(&Uint8Array::from(content.as_ref()));
    let blob = Blob::new_with_u8_array_sequence(&pieces).map_err(failed)?;
    match path.strip_prefix(DOWNLOADS) {
        Ok(name) => download(&name.to_string_lossy(), &blob).map_err(failed),
        Err(_) => {
            HERE.with_borrow_mut(|here| here.insert(path.to_owned(), blob));
            Ok(())
        }
    }
}

/// The browser puts it with the downloads, or asks where it goes.
fn download(name: &str, content: &Blob) -> Result<(), JsValue> {
    let address = Url::create_object_url_with_blob(content)?;
    let link: HtmlAnchorElement = document()?.create_element("a")?.unchecked_into();
    link.set_href(&address);
    link.set_download(name);
    link.click();
    // The browser has begun to read it by then.
    hub_tasks::spawn(async move {
        hub_tasks::sleep(std::time::Duration::from_secs(60)).await;
        let _ = Url::revoke_object_url(&address);
    });
    Ok(())
}
