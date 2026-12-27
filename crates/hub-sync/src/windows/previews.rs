//! Pictures of files whose content is still on the hub. Explorer asks for them while it shows a folder, and gets the
//! small one that the hub has anyway, so that looking at a thousand photos does not fetch a thousand photos.
//!
//! Windows knows by the number in the registry whom to ask, and finds us because we say that we are there.
#![allow(unsafe_code)]

use std::{
    collections::HashSet,
    fs, io,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use hub_client::{
    Error as HubError, Session, Source as Local,
    protocol::{FileKind, PreviewSize},
};
use hub_tasks::wait_here;
use image::{DynamicImage, ImageFormat, RgbaImage};
use parking_lot::Mutex;
use tokio::{
    runtime::Handle,
    time::{sleep, timeout},
};
use uuid::Uuid;
use windows::{
    Win32::{
        Foundation::{CLASS_E_NOAGGREGATION, E_POINTER},
        Graphics::Gdi::{BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateDIBSection, DIB_RGB_COLORS, HBITMAP},
        Storage::FileSystem::FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        System::Com::{
            CLSCTX_LOCAL_SERVER, CO_MTA_USAGE_COOKIE, CoDecrementMTAUsage, CoIncrementMTAUsage, CoRegisterClassObject,
            CoRevokeClassObject, CoTaskMemFree, IClassFactory, IClassFactory_Impl, REGCLS_MULTIPLEUSE,
        },
        UI::Shell::{
            IInitializeWithItem, IInitializeWithItem_Impl, IShellItem, IThumbnailProvider, IThumbnailProvider_Impl,
            SIGDN_FILESYSPATH, WTS_ALPHATYPE, WTS_E_EXTRACTIONPENDING, WTS_E_FAILEDEXTRACTION, WTSAT_RGB,
        },
    },
    core::{BOOL, GUID, IUnknown, Interface, Ref, Result, implement},
};
use windows_registry::LOCAL_MACHINE;

use super::{
    Label, WindowsDisk, is_as_it_came, plain,
    tell::{Told, tell},
};
use crate::place::Node;

/// Where Windows keeps what it knows about such folders.
const FOLDERS: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\SyncRootManager";

/// Explorer has other things to do, too.
const PATIENCE: Duration = Duration::from_secs(20);

/// Seconds between one look and the next at whether the hub has made a picture by now.
const WAITS: [u64; 9] = [1, 2, 4, 8, 16, 32, 64, 128, 256];

struct Source {
    session: Session,
    runtime: Handle,
    /// The pictures that the hub still has to make.
    awaited: Mutex<HashSet<Uuid>>,
}

impl Source {
    /// Windows asks again when it hears that something is different.
    fn wait_for(self: &Arc<Self>, id: Uuid, path: PathBuf) {
        if !self.awaited.lock().insert(id) {
            return;
        }
        let this = self.clone();
        self.runtime.spawn(async move {
            for pause in WAITS {
                sleep(Duration::from_secs(pause)).await;
                match this.session.file(id).await {
                    Ok(file) if file.has_preview => {
                        tell(Told::Changed, &path);
                        break;
                    }
                    Ok(_) | Err(HubError::Unreachable) => {}
                    Err(_) => break,
                }
            }
            this.awaited.lock().remove(&id);
        });
    }
}

/// Explorer can ask for as long as this lives.
pub struct Previews {
    registered: u32,
    stays: CO_MTA_USAGE_COOKIE,
}

// SAFETY: Windows takes back both on any thread, and only their owner gives them back.
unsafe impl Send for Previews {}

impl Previews {
    /// `folder` is what Windows calls it. Each person has a number of their own, because several folders may be there.
    pub fn new(folder: &str, person: Uuid, session: Session, runtime: Handle) -> io::Result<Self> {
        let number = Uuid::from_u128(person.as_u128() ^ 0x7be2_4d0c_91f3_4a6e_b8d5_0c6f_e13a_9427);
        let maker: IClassFactory =
            Maker { source: Arc::new(Source { session, runtime, awaited: Mutex::default() }) }.into();
        // SAFETY: What is handed over lives for as long as Windows needs it, because it counts who has it.
        let this = unsafe {
            // So that calls can come at any time, whatever this thread does.
            let stays = CoIncrementMTAUsage().map_err(plain)?;
            let number = GUID::from_u128(number.as_u128());
            match CoRegisterClassObject(&number, &maker, CLSCTX_LOCAL_SERVER, REGCLS_MULTIPLEUSE) {
                Ok(registered) => Self { registered, stays },
                Err(error) => {
                    let _ = CoDecrementMTAUsage(stays);
                    return Err(plain(error));
                }
            }
        };
        let number = format!("{{{}}}", number.hyphenated().to_string().to_uppercase());
        let key =
            LOCAL_MACHINE.options().read().write().open(format!(r"{FOLDERS}\{folder}")).map_err(io::Error::other)?;
        if key.get_string("ThumbnailProvider").ok().as_ref() != Some(&number) {
            key.set_string("ThumbnailProvider", &number).map_err(io::Error::other)?;
        }
        Ok(this)
    }
}

impl Drop for Previews {
    fn drop(&mut self) {
        // SAFETY: Both came from Windows, and nobody else gives them back.
        unsafe {
            let _ = CoRevokeClassObject(self.registered);
            let _ = CoDecrementMTAUsage(self.stays);
        }
    }
}

#[implement(IClassFactory)]
struct Maker {
    source: Arc<Source>,
}

impl IClassFactory_Impl for Maker_Impl {
    fn CreateInstance(&self, outer: Ref<IUnknown>, what: *const GUID, made: *mut *mut core::ffi::c_void) -> Result<()> {
        if outer.is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let new: IUnknown = Preview { source: self.source.clone(), of: Mutex::new(None) }.into();
        // SAFETY: Windows says what it wants and where to put it.
        unsafe { new.query(what, made).ok() }
    }

    fn LockServer(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
}

/// The picture of one file.
#[implement(IThumbnailProvider, IInitializeWithItem)]
struct Preview {
    source: Arc<Source>,
    of: Mutex<Option<(Option<Uuid>, PathBuf)>>,
}

/// Which file of the hub this is, by what stands next to it. The hub knows nothing about what somebody just changed.
fn which(path: &Path) -> Result<Option<Uuid>> {
    let info = WindowsDisk::peek(path)?.info()?;
    let size = fs::symlink_metadata(path)?.len();
    Ok(match Label::of(info.as_ref()).map(|label| label.tag.node) {
        Some(Node::Item(id)) if is_as_it_came(info.as_ref(), size) => Some(id),
        _ => None,
    })
}

impl IInitializeWithItem_Impl for Preview_Impl {
    fn Initialize(&self, item: Ref<IShellItem>, _: u32) -> Result<()> {
        // SAFETY: Windows made this text for us, and we give it back when we have a copy.
        let path = unsafe {
            let name = item.ok()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = name.to_hstring();
            CoTaskMemFree(Some(name.as_ptr().cast()));
            PathBuf::from(path.to_os_string())
        };
        *self.of.lock() = Some((which(&path)?, path));
        Ok(())
    }
}

impl IThumbnailProvider_Impl for Preview_Impl {
    fn GetThumbnail(&self, size: u32, picture: *mut HBITMAP, alpha: *mut WTS_ALPHATYPE) -> Result<()> {
        if picture.is_null() || alpha.is_null() {
            return Err(E_POINTER.into());
        }
        let size = size.max(1);
        let (id, path) = self.of.lock().clone().ok_or(WTS_E_FAILEDEXTRACTION)?;
        let from_hub = match id {
            Some(id) => self.ask_hub(id, &path, size),
            None => Err(WTS_E_FAILEDEXTRACTION.into()),
        };
        // Windows does not look into the file itself when we have nothing.
        let all = from_hub.or_else(|error| from_content(&path).ok_or(error))?;
        let small = if all.width().max(all.height()) > size { all.thumbnail(size, size) } else { all };
        // SAFETY: Both are there to be filled in.
        unsafe {
            *picture = bitmap(&small.into_rgba8())?;
            *alpha = WTSAT_RGB;
        }
        Ok(())
    }
}

impl Preview {
    fn ask_hub(&self, id: Uuid, path: &Path, size: u32) -> Result<DynamicImage> {
        let which = if size > 560 { PreviewSize::Large } else { PreviewSize::Small };
        let session = &self.source.session;
        let ask = async {
            match session.preview(id, which).await {
                // Most files have none, but the one of a new photo may only not be ready.
                Err(HubError::Refused(_)) => {
                    let file = session.file(id).await?;
                    Ok(Err(matches!(file.kind, FileKind::Photo | FileKind::Video)))
                }
                jpeg => jpeg.map(Ok),
            }
        };
        let jpeg = match wait_here(&self.source.runtime, async { timeout(PATIENCE, ask).await }) {
            Some(Ok(Ok(Ok(jpeg)))) => jpeg,
            Some(Ok(Ok(Err(true)))) => {
                self.source.wait_for(id, path.into());
                return Err(WTS_E_EXTRACTIONPENDING.into());
            }
            Some(Ok(Ok(Err(false)) | Err(HubError::Refused(_)))) => return Err(WTS_E_FAILEDEXTRACTION.into()),
            Some(Ok(Err(error))) => {
                tracing::debug!(%id, %error, "a preview does not arrive");
                return Err(WTS_E_EXTRACTIONPENDING.into());
            }
            Some(Err(_)) | None => return Err(WTS_E_EXTRACTIONPENDING.into()),
        };
        image::load_from_memory_with_format(&jpeg, ImageFormat::Jpeg).map_err(|error| {
            tracing::debug!(%id, %error, "a preview makes no sense");
            WTS_E_FAILEDEXTRACTION.into()
        })
    }
}

/// What a photo or video looks like that is on this computer. Fetches nothing.
fn from_content(path: &Path) -> Option<DynamicImage> {
    if fs::metadata(path).ok()?.file_attributes() & FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0 != 0 {
        return None;
    }
    // A broken file must not take Windows' call, and with it the app, down.
    let look = || Local::File(path.into()).picture().ok().flatten();
    Some(std::panic::catch_unwind(look).ok()??.0)
}

/// In the way that Windows wants it. Whoever gets it gives it back.
fn bitmap(picture: &RgbaImage) -> Result<HBITMAP> {
    let (width, height) = (picture.width() as i32, picture.height() as i32);
    let what = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            // From the top.
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    // SAFETY: Windows makes room for as many points as were asked for, with four bytes each, and says where.
    unsafe {
        let made = CreateDIBSection(None, &what, DIB_RGB_COLORS, &mut bits, None, 0)?;
        let bits = std::slice::from_raw_parts_mut(bits.cast::<u8>(), picture.as_raw().len());
        for (to, from) in bits.as_chunks_mut::<4>().0.iter_mut().zip(picture.pixels()) {
            // Transparent pictures lie on white, as those of the hub do.
            let [r, g, b, a] = from.0.map(u16::from);
            let on_white = |color: u16| ((color * a + 255 * (255 - a)) / 255) as u8;
            *to = [on_white(b), on_white(g), on_white(r), 255];
        }
        Ok(made)
    }
}
