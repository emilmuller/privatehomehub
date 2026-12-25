//! An AppContainer, which Windows uses for apps from the Store. It can only open what has been opened up to it or to all
//! of its kind, such as Windows itself and most installed programs, and it has no network unless somebody gives it one.
//!
//! What a program may change is opened up to its own container. What it may only read is opened up to a capability that all
//! of them have, so that a folder with thousands of files needs that only once.
#![allow(unsafe_code)]

use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    fs::File,
    io,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use windows::{
    Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, HANDLE, HANDLE_FLAG_INHERIT, HLOCAL, LocalFree, SetHandleInformation},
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
            OBJECT_INHERIT_ACE, PSECURITY_DESCRIPTOR, PSID, SECURITY_CAPABILITIES, SID_AND_ATTRIBUTES,
        },
        Storage::FileSystem::{DELETE, FILE_DELETE_CHILD, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE},
        System::{
            JobObjects::{
                CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_UILIMIT_DESKTOP,
                JOB_OBJECT_UILIMIT_DISPLAYSETTINGS, JOB_OBJECT_UILIMIT_EXITWINDOWS, JOB_OBJECT_UILIMIT_GLOBALATOMS,
                JOB_OBJECT_UILIMIT_HANDLES, JOB_OBJECT_UILIMIT_READCLIPBOARD, JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS,
                JOB_OBJECT_UILIMIT_WRITECLIPBOARD, JOBOBJECT_BASIC_UI_RESTRICTIONS,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOBOBJECTINFOCLASS, JobObjectBasicUIRestrictions,
                JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
            },
            SystemServices::SE_GROUP_ENABLED,
            Threading::{
                BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
                DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess, INFINITE,
                InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                PROC_THREAD_ATTRIBUTE_JOB_LIST, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, PROCESS_INFORMATION,
                STARTF_USESTDHANDLES, STARTUPINFOEXW, STARTUPINFOW, UpdateProcThreadAttribute, WaitForSingleObject,
            },
        },
    },
    core::{HSTRING, PWSTR, Result, w},
};

use crate::{Program, Running};

pub fn is_possible() -> bool {
    Sid::of_container("PrivateHomeHub").is_ok() && Sid::of_readers().is_ok()
}

pub struct Child {
    /// Has everything in it that the program starts, and ends all of that when it is closed.
    job: OwnedHandle,
    process: Arc<OwnedHandle>,
    /// Goes last, when nothing runs in it any more.
    _registered: Registered,
    is_stopped: bool,
}

impl Child {
    pub async fn end(&mut self) -> Option<i32> {
        let process = self.process.clone();
        let wait = move || {
            let mut code = 0;
            // SAFETY: The handle is open for as long as `process` is there.
            unsafe {
                WaitForSingleObject(raw(&process), INFINITE);
                GetExitCodeProcess(raw(&process), &mut code).ok()?;
            }
            Some(code as i32)
        };
        let code = tokio::task::spawn_blocking(wait).await.ok()??;
        (!self.is_stopped).then_some(code)
    }

    pub fn stop(&mut self) {
        self.is_stopped = true;
        // SAFETY: The handle is open.
        let _ = unsafe { TerminateJobObject(raw(&self.job), 1) };
    }
}

/// Where something really is. Whoever is let into a link is not let into what it leads to.
fn real(place: &Path) -> io::Result<PathBuf> {
    let real = place.canonicalize()?;
    // Not every part of Windows understands this way to write it, which `canonicalize` prefers.
    let short =
        real.to_str().and_then(|path| path.strip_prefix(r"\\?\")).filter(|path| path.as_bytes().get(1) == Some(&b':'));
    Ok(short.map(PathBuf::from).unwrap_or(real))
}

pub fn start(program: &Program) -> io::Result<Running> {
    let real_ones = |places: &[PathBuf]| places.iter().map(|place| real(place)).collect::<io::Result<Vec<_>>>();
    let program = &Program {
        file: real(&program.file)?,
        folder: real(&program.folder)?,
        reads: real_ones(&program.reads)?,
        writes: real_ones(&program.writes)?,
        ..program.clone()
    };
    let (container, readers) = (Sid::of_container(&program.name)?, Sid::of_readers()?);
    let to_read = FILE_GENERIC_READ.0 | FILE_GENERIC_EXECUTE.0;
    for place in &program.reads {
        open_up(place, &readers, to_read, false)?;
    }
    for place in &program.writes {
        let all = to_read | FILE_GENERIC_WRITE.0 | DELETE.0 | FILE_DELETE_CHILD.0;
        // Again each time, because files that somebody has moved in here are still closed.
        open_up(place, &container, all, true)?;
    }
    let job = job()?;
    let stdin = OwnedHandle::from(File::open("NUL")?);
    let (stdout, its_stdout) = io::pipe()?;
    let (stderr, its_stderr) = io::pipe()?;
    let its = [stdin, OwnedHandle::from(its_stdout), OwnedHandle::from(its_stderr)];
    let registered = Registered::new(&program.name)?;
    let process = create(program, &container, &readers, &job, &its)?;
    let output = |pipe: io::PipeReader| Some(Box::new(tokio::fs::File::from_std(OwnedHandle::from(pipe).into())) as _);
    Ok(Running {
        stdout: output(stdout),
        stderr: output(stderr),
        child: Child { job, process: Arc::new(process), _registered: registered, is_stopped: false },
    })
}

fn raw(handle: &OwnedHandle) -> HANDLE {
    HANDLE(handle.as_raw_handle())
}

fn create(
    program: &Program,
    container: &Sid,
    readers: &Sid,
    job: &OwnedHandle,
    its: &[OwnedHandle; 3],
) -> Result<OwnedHandle> {
    let its = its.each_ref().map(raw);
    let mut capabilities = [SID_AND_ATTRIBUTES { Sid: readers.raw(), Attributes: SE_GROUP_ENABLED as u32 }];
    let security = SECURITY_CAPABILITIES {
        AppContainerSid: container.raw(),
        Capabilities: capabilities.as_mut_ptr(),
        CapabilityCount: capabilities.len() as u32,
        Reserved: 0,
    };
    let jobs = [raw(job)];
    let file = HSTRING::from(program.file.as_os_str());
    let folder = HSTRING::from(program.folder.as_os_str());
    let mut line = command_line(&program.file, &program.args);
    let environment = environment(&program.envs);
    let mut size = 0;
    let mut made = PROCESS_INFORMATION::default();
    // SAFETY: Everything that is pointed to lives until the end of this function, and has the size that is given.
    unsafe {
        for handle in its {
            SetHandleInformation(handle, HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT)?;
        }
        // The first time it only says how much room it needs.
        let _ = InitializeProcThreadAttributeList(None, 3, None, &mut size);
        let mut room = vec![0_usize; size.div_ceil(size_of::<usize>())];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(room.as_mut_ptr().cast());
        InitializeProcThreadAttributeList(Some(list), 3, None, &mut size)?;
        let mut begin = || {
            let set = |what: u32, value: *const _, size| {
                UpdateProcThreadAttribute(list, 0, what as usize, Some(value), size, None, None)
            };
            set(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, (&raw const security).cast(), size_of_val(&security))?;
            set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, its.as_ptr().cast(), size_of_val(&its))?;
            set(PROC_THREAD_ATTRIBUTE_JOB_LIST, jobs.as_ptr().cast(), size_of_val(&jobs))?;
            let about = STARTUPINFOEXW {
                StartupInfo: STARTUPINFOW {
                    cb: size_of::<STARTUPINFOEXW>() as u32,
                    dwFlags: STARTF_USESTDHANDLES,
                    hStdInput: its[0],
                    hStdOutput: its[1],
                    hStdError: its[2],
                    ..Default::default()
                },
                lpAttributeList: list,
            };
            CreateProcessW(
                &file,
                Some(PWSTR(line.as_mut_ptr())),
                None,
                None,
                true,
                // The person works on the same computer.
                CREATE_NO_WINDOW
                    | CREATE_UNICODE_ENVIRONMENT
                    | EXTENDED_STARTUPINFO_PRESENT
                    | BELOW_NORMAL_PRIORITY_CLASS,
                Some(environment.as_ptr().cast()),
                &folder,
                &about.StartupInfo,
                &mut made,
            )
        };
        let begun = begin();
        DeleteProcThreadAttributeList(list);
        begun?;
        drop(OwnedHandle::from_raw_handle(made.hThread.0));
        Ok(OwnedHandle::from_raw_handle(made.hProcess.0))
    }
}

fn job() -> Result<OwnedHandle> {
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // Windows, the clipboard and settings of others.
    let others = JOBOBJECT_BASIC_UI_RESTRICTIONS {
        UIRestrictionsClass: JOB_OBJECT_UILIMIT_DESKTOP
            | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
            | JOB_OBJECT_UILIMIT_EXITWINDOWS
            | JOB_OBJECT_UILIMIT_GLOBALATOMS
            | JOB_OBJECT_UILIMIT_HANDLES
            | JOB_OBJECT_UILIMIT_READCLIPBOARD
            | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
            | JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
    };
    fn set<T>(job: &OwnedHandle, what: JOBOBJECTINFOCLASS, value: &T) -> Result<()> {
        // SAFETY: `value` is what belongs to `what`, and has the size that is given.
        unsafe { SetInformationJobObject(raw(job), what, ptr::from_ref(value).cast(), size_of::<T>() as u32) }
    }
    // SAFETY: Nobody else has the new handle.
    let job = unsafe { OwnedHandle::from_raw_handle(CreateJobObjectW(None, None)?.0) };
    set(&job, JobObjectExtendedLimitInformation, &limits)?;
    set(&job, JobObjectBasicUIRestrictions, &others)?;
    Ok(job)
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

/// What every program of Windows expects, and what this one was given. Each as `name=value`, in order, with nothing at
/// the end.
fn environment(own: &[(&'static str, OsString)]) -> Vec<u16> {
    // Windows starts nothing in a container without the last ones, and then puts folders of the container there.
    const USUAL: [&str; 12] = [
        "SystemRoot",
        "SystemDrive",
        "windir",
        "ComSpec",
        "PATHEXT",
        "OS",
        "NUMBER_OF_PROCESSORS",
        "PROCESSOR_ARCHITECTURE",
        "ProgramData",
        "LOCALAPPDATA",
        "TEMP",
        "TMP",
    ];
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let mut path = root.clone();
    path.push(r"\System32;");
    path.push(root);
    let usual = USUAL.into_iter().filter_map(|name| Some((name, std::env::var_os(name)?)));
    let all = usual.chain([("PATH", path)]).chain(own.iter().cloned());
    let all: BTreeMap<String, OsString> = all.map(|(name, value)| (name.to_uppercase(), value)).collect();
    let mut block = Vec::new();
    for (name, value) in all {
        block.extend(name.encode_utf16().chain([u16::from(b'=')]).chain(value.encode_wide()).chain([0]));
    }
    block.push(0);
    block
}

fn command_line(file: &Path, args: &[OsString]) -> Vec<u16> {
    let mut line = Vec::new();
    for (at, part) in [file.as_os_str()].into_iter().chain(args.iter().map(OsString::as_os_str)).enumerate() {
        if at > 0 {
            line.push(u16::from(b' '));
        }
        quote(part, &mut line);
    }
    line.push(0);
    line
}

/// The way that programs take their command line apart again: a backslash only means something special before a quote. Some
/// parts of Windows do not know quotes around what needs none.
fn quote(part: &OsStr, line: &mut Vec<u16>) {
    const QUOTE: u16 = b'"' as u16;
    const BACKSLASH: u16 = b'\\' as u16;
    if !part.is_empty() && !part.encode_wide().any(|letter| b" \t\"".map(u16::from).contains(&letter)) {
        return line.extend(part.encode_wide());
    }
    line.push(QUOTE);
    let mut backslashes = 0;
    for letter in part.encode_wide() {
        if letter == QUOTE {
            line.extend(std::iter::repeat_n(BACKSLASH, backslashes + 1));
        }
        backslashes = if letter == BACKSLASH { backslashes + 1 } else { 0 };
        line.push(letter);
    }
    line.extend(std::iter::repeat_n(BACKSLASH, backslashes));
    line.push(QUOTE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_arrive_as_they_are() {
        let line = command_line(Path::new(r"C:\a b\p.exe"), &["/c".into(), r#"say "hi"\"#.into(), "".into()]);
        let line = String::from_utf16(&line).unwrap();
        assert_eq!(line, "\"C:\\a b\\p.exe\" /c \"say \\\"hi\\\"\\\\\" \"\"\0");
    }
}
