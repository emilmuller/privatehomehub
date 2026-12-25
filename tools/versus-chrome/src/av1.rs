//! AV1 with libaom, which is what Chrome uses as well. So a comparison is about the calls, and not about who compresses
//! pictures better.

use std::ptr;

#[repr(C)]
struct RawMaker {
    _private: [u8; 0],
}
#[repr(C)]
struct RawOpener {
    _private: [u8; 0],
}

unsafe extern "C" {
    fn maker_new(width: u32, height: u32, kilobits: u32) -> *mut RawMaker;
    fn maker_tune(it: *mut RawMaker, kilobits: u32);
    fn maker_make(it: *mut RawMaker, i420: *mut u8, pace: u32, whole: i32, loose: i32, out: *mut *const u8) -> usize;
    fn maker_free(it: *mut RawMaker);
    fn opener_new() -> *mut RawOpener;
    fn opener_open(it: *mut RawOpener, data: *const u8, size: usize, out: *mut u8, most: usize) -> u32;
    fn opener_free(it: *mut RawOpener);
}

pub struct Maker {
    raw: *mut RawMaker,
    pub width: u32,
    pub height: u32,
    kilobits: u32,
}

impl Maker {
    pub fn new(width: u32, height: u32, bits: u32) -> Self {
        let kilobits = (bits / 1000).max(1);
        // SAFETY: It takes any numbers.
        let raw = unsafe { maker_new(width, height, kilobits) };
        assert!(!raw.is_null(), "libaom does not want {width} x {height}");
        Self { raw, width, height, kilobits }
    }

    pub fn tune(&mut self, bits: u32) {
        let kilobits = (bits / 1000).max(1);
        if kilobits.abs_diff(self.kilobits) > self.kilobits / 50 {
            self.kilobits = kilobits;
            // SAFETY: It exists until this is dropped.
            unsafe { maker_tune(self.raw, kilobits) };
        }
    }

    /// Nothing builds on a loose picture.
    pub fn make(&mut self, i420: &mut [u8], pace: u32, whole: bool, loose: bool) -> Vec<u8> {
        assert_eq!(i420.len(), (self.width * self.height * 3 / 2) as usize);
        let mut out = ptr::null();
        // SAFETY: The picture is as large as it has to be, and what comes out is copied before anything else happens.
        unsafe {
            let size = maker_make(self.raw, i420.as_mut_ptr(), pace, whole.into(), loose.into(), &mut out);
            assert!(size > 0, "a picture could not be compressed");
            std::slice::from_raw_parts(out, size).to_vec()
        }
    }
}

impl Drop for Maker {
    fn drop(&mut self) {
        // SAFETY: Nothing uses it afterwards.
        unsafe { maker_free(self.raw) };
    }
}

pub struct Opener(*mut RawOpener);

impl Opener {
    pub fn new() -> Self {
        // SAFETY: Nothing can go wrong with nothing.
        let raw = unsafe { opener_new() };
        assert!(!raw.is_null());
        Self(raw)
    }

    /// Width, height and the picture itself.
    pub fn open(&mut self, data: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
        let mut out = vec![0; 1920 * 1080 * 3 / 2];
        // SAFETY: It writes no more than what there is room for.
        let shape = unsafe { opener_open(self.0, data.as_ptr(), data.len(), out.as_mut_ptr(), out.len()) };
        let (width, height) = (shape >> 16, shape & 0xffff);
        out.truncate((width * height * 3 / 2) as usize);
        (shape > 0).then_some((width, height, out))
    }
}

impl Drop for Opener {
    fn drop(&mut self) {
        // SAFETY: Nothing uses it afterwards.
        unsafe { opener_free(self.0) };
    }
}
