//! Media Foundation and Direct3D. Graphics cards of all makers work through them.
#![allow(unsafe_code)]

mod camera;
mod compressor;
mod film;
mod gpu;
mod lent;
mod offers;
mod opener;
mod screen;

pub use camera::{Camera, cameras};
pub use compressor::Compressor;
pub use film::{FilmOpener, Plain};
pub use gpu::{Gpu, Texture};
pub use lent::{Handles, Lent, Turn};
pub use offers::{glimpse, offers};
pub use opener::Opener;
pub use screen::Screen;

use windows::{
    Win32::Media::MediaFoundation::*,
    core::{GUID, PWSTR},
};

use crate::{Coding, Shape};

fn format_of(coding: Coding) -> GUID {
    match coding {
        Coding::Av1 => MFVideoFormat_AV1,
        Coding::Hevc => MFVideoFormat_HEVC,
        Coding::H264 | Coding::Unknown => MFVideoFormat_H264,
    }
}

fn two(high: u32, low: u32) -> u64 {
    u64::from(high) << 32 | u64::from(low)
}

fn video_type(format: GUID, shape: Shape) -> windows::core::Result<IMFMediaType> {
    // SAFETY: a new type that is only filled in.
    unsafe {
        let kind = MFCreateMediaType()?;
        kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        kind.SetGUID(&MF_MT_SUBTYPE, &format)?;
        kind.SetUINT64(&MF_MT_FRAME_SIZE, two(shape.width, shape.height))?;
        kind.SetUINT64(&MF_MT_FRAME_RATE, two(shape.pace, 1))?;
        kind.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, two(1, 1))?;
        kind.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        Ok(kind)
    }
}

/// A text that Windows made for us.
fn take_text(text: PWSTR) -> String {
    // SAFETY: Windows gave it to us, it ends with a zero, and nobody else will free it.
    unsafe {
        let read = text.to_string().unwrap_or_default();
        windows::Win32::System::Com::CoTaskMemFree(Some(text.0.cast()));
        read
    }
}

/// A list of things that Windows made for us.
unsafe fn take_list(list: *mut Option<IMFActivate>, count: u32) -> Vec<IMFActivate> {
    if list.is_null() {
        return Vec::new();
    }
    // SAFETY: the caller got `list` with `count` entries from Windows. Each is taken once, then the list is freed.
    unsafe {
        let taken = (0..count as usize).filter_map(|n| list.add(n).read()).collect();
        windows::Win32::System::Com::CoTaskMemFree(Some(list.cast()));
        taken
    }
}
