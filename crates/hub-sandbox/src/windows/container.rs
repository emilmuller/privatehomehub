//! An AppContainer, for a Windows without [process security environments](super::environment). It can only open what has
//! been opened up to it or to all of its kind, such as Windows itself and most installed programs, and it has no network.
//!
//! What a program may change is opened up to its own container. What it may only read is opened up to a capability that all
//! of them have, so that a folder with thousands of files needs that only once.

use std::{
    io,
    path::Path,
    ptr,
    sync::{Mutex, MutexGuard, PoisonError},
};

use windows::{
    Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, HLOCAL, LocalFree},
        Security::{
            ACL,
            Authorization::{
                EXPLICIT_ACCESS_W, GRANT_ACCESS, GetExplicitEntriesFromAclW, GetNamedSecurityInfoW, SE_FILE_OBJECT,
                SetEntriesInAclW, SetNamedSecurityInfoW, TRUSTEE_IS_SID, TRUSTEE_W,
            },
            CONTAINER_INHERIT_ACE, CopySid, DACL_SECURITY_INFORMATION, DeriveCapabilitySidsFromName, EqualSid, FreeSid,
            GetLengthSid,
            Isolation::{
                CreateAppContainerProfile, DeleteAppContainerProfile, DeriveAppContainerSidFromAppContainerName,
            },
            OBJECT_INHERIT_ACE, PSECURITY_DESCRIPTOR, PSID, SID_AND_ATTRIBUTES,
        },
        Storage::FileSystem::{DELETE, FILE_DELETE_CHILD, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE},
        System::SystemServices::SE_GROUP_ENABLED,
    },
    core::{HSTRING, PWSTR, Result, w},
};

use crate::Program;

pub fn is_possible() -> bool {
    Sid::of_container("PrivateHomeHub").is_ok() && Sid::of_readers().is_ok()
}

pub struct Container {
    sid: Sid,
    readers: Sid,
    _registered: Registered,
}

impl Container {
    /// The places of the program have to be the real ones, because whoever is let into a link is not let into what it
    /// leads to.
    pub fn new(program: &Program) -> io::Result<Self> {
        let (sid, readers) = (Sid::of_container(&program.name)?, Sid::of_readers()?);
        let to_read = FILE_GENERIC_READ.0 | FILE_GENERIC_EXECUTE.0;
        for place in &program.reads {
            open_up(place, &readers, to_read, false)?;
        }
        for place in &program.writes {
            let all = to_read | FILE_GENERIC_WRITE.0 | DELETE.0 | FILE_DELETE_CHILD.0;
            // Again each time, because files that somebody has moved in here are still closed.
            open_up(place, &sid, all, true)?;
        }
        Ok(Self { sid, readers, _registered: Registered::new(&program.name)? })
    }

    /// Itself, and what it is allowed besides. Both only point to this.
    pub fn raw(&self) -> (PSID, SID_AND_ATTRIBUTES) {
        (self.sid.raw(), SID_AND_ATTRIBUTES { Sid: self.readers.raw(), Attributes: SE_GROUP_ENABLED as u32 })
    }
}

/// Windows only starts something in a container that it knows, and makes a few folders for each. So it only knows those
/// in which something runs. What was opened up to one stays open to the next one with the same name.
struct Registered(String);

/// Each name as often as it is used.
static IN_USE: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn in_use() -> MutexGuard<'static, Vec<String>> {
    IN_USE.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Registered {
    fn new(name: &str) -> Result<Self> {
        let mut in_use = in_use();
        if !in_use.iter().any(|other| other == name) {
            let text = HSTRING::from(name);
            // SAFETY: What comes back is freed once.
            match unsafe { CreateAppContainerProfile(&text, &text, &text, None) } {
                Ok(sid) => drop(unsafe { FreeSid(sid) }),
                // Left over from an app that ended without a goodbye.
                Err(error) if error.code() == ERROR_ALREADY_EXISTS.to_hresult() => {}
                Err(error) => return Err(error),
            }
        }
        in_use.push(name.to_owned());
        Ok(Self(name.to_owned()))
    }
}

impl Drop for Registered {
    fn drop(&mut self) {
        let mut in_use = in_use();
        if let Some(at) = in_use.iter().position(|name| *name == self.0) {
            in_use.swap_remove(at);
        }
        if !in_use.contains(&self.0) {
            // SAFETY: It only takes a text.
            let _ = unsafe { DeleteAppContainerProfile(&HSTRING::from(self.0.as_str())) };
        }
    }
}

/// Whom something is opened up to. A SID is made of parts with 32 bits.
struct Sid(Vec<u32>);

impl Sid {
    /// Of all programs with this name.
    fn of_container(name: &str) -> Result<Self> {
        // SAFETY: It is freed once, after it was copied.
        unsafe {
            let sid = DeriveAppContainerSidFromAppContainerName(&HSTRING::from(name))?;
            let copy = Self::copy(sid);
            FreeSid(sid);
            copy
        }
    }

    /// Of every program that this starts.
    fn of_readers() -> Result<Self> {
        let (mut groups, mut group_count, mut sids, mut count) = (ptr::null_mut(), 0, ptr::null_mut(), 0);
        // SAFETY: Both lists are as long as it says, with one part at least, and are freed once.
        unsafe {
            let name = w!("privateHomeHubSandbox");
            DeriveCapabilitySidsFromName(name, &mut groups, &mut group_count, &mut sids, &mut count)?;
            let copy = Self::copy(*sids);
            for (list, count) in [(groups, group_count), (sids, count)] {
                for at in 0..count as usize {
                    LocalFree(Some(HLOCAL((*list.add(at)).0)));
                }
                LocalFree(Some(HLOCAL(list.cast())));
            }
            copy
        }
    }

    /// # Safety
    /// It has to be a SID.
    unsafe fn copy(sid: PSID) -> Result<Self> {
        // SAFETY: The copy has as much room as the SID needs.
        unsafe {
            let length = GetLengthSid(sid);
            let mut copy = vec![0; length.div_ceil(4) as usize];
            CopySid(length, PSID(copy.as_mut_ptr().cast()), sid)?;
            Ok(Self(copy))
        }
    }

    /// Nobody changes it, although the type would allow that.
    fn raw(&self) -> PSID {
        PSID(self.0.as_ptr().cast_mut().cast())
    }
}

/// Lets somebody into a folder and everything in it, also what comes later. For a large folder this takes a while, so
/// without `again` nothing happens if it is open already.
fn open_up(place: &Path, to: &Sid, rights: u32, again: bool) -> Result<()> {
    let name = HSTRING::from(place.as_os_str());
    let (mut now, mut about) = (ptr::null_mut(), PSECURITY_DESCRIPTOR::default());
    // SAFETY: What Windows hands out is valid until it is freed, which happens once and at the end.
    unsafe {
        let what = DACL_SECURITY_INFORMATION;
        GetNamedSecurityInfoW(&name, SE_FILE_OBJECT, what, None, None, Some(&mut now), None, &mut about).ok()?;
        let open = || {
            if !again && is_open(now, to, rights) {
                return Ok(());
            }
            let entry = EXPLICIT_ACCESS_W {
                grfAccessPermissions: rights,
                grfAccessMode: GRANT_ACCESS,
                grfInheritance: CONTAINER_INHERIT_ACE | OBJECT_INHERIT_ACE,
                Trustee: TRUSTEE_W {
                    TrusteeForm: TRUSTEE_IS_SID,
                    ptstrName: PWSTR(to.raw().0.cast()),
                    ..Default::default()
                },
            };
            let mut new = ptr::null_mut();
            SetEntriesInAclW(Some(&[entry]), Some(now), &mut new).ok()?;
            let set = SetNamedSecurityInfoW(&name, SE_FILE_OBJECT, what, None, None, Some(new), None).ok();
            LocalFree(Some(HLOCAL(new.cast())));
            set
        };
        let opened = open();
        LocalFree(Some(HLOCAL(about.0)));
        opened
    }
}

/// # Safety
/// It has to be an ACL.
unsafe fn is_open(acl: *const ACL, to: &Sid, rights: u32) -> bool {
    let (mut count, mut entries) = (0, ptr::null_mut::<EXPLICIT_ACCESS_W>());
    // SAFETY: The list is as long as it says and is freed once. Its trustees are SIDs where they say so.
    unsafe {
        if GetExplicitEntriesFromAclW(acl, &mut count, &mut entries).is_err() || entries.is_null() {
            return false;
        }
        let is_there = std::slice::from_raw_parts(entries, count as usize).iter().any(|entry| {
            entry.Trustee.TrusteeForm == TRUSTEE_IS_SID
                && EqualSid(PSID(entry.Trustee.ptstrName.0.cast()), to.raw()).is_ok()
                && entry.grfAccessPermissions & rights == rights
        });
        LocalFree(Some(HLOCAL(entries.cast())));
        is_there
    }
}

