//! What the thread of the windows is in the middle of while it stands still, by the names of the functions, also those of
//! Windows and the driver of the graphics card. Another thread stops it for a moment again and again, and writes down
//! where it is.

use std::{
    collections::HashMap,
    ffi::{CString, c_void},
    ptr::{null_mut, with_exposed_provenance_mut},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::Duration,
};

use windows::{
    Win32::{
        Foundation::{HANDLE, HMODULE},
        System::{
            Diagnostics::Debug::{
                CONTEXT, CONTEXT_FULL_AMD64, GetThreadContext, RtlLookupFunctionEntry, RtlVirtualUnwind,
                UNW_FLAG_NHANDLER,
            },
            LibraryLoader::{
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                GetModuleFileNameW, GetModuleHandleExW, GetProcAddress,
            },
            Threading::{
                GetCurrentThreadId, GetCurrentThreadStackLimits, OpenThread, ResumeThread, SuspendThread,
                THREAD_GET_CONTEXT, THREAD_SUSPEND_RESUME,
            },
        },
    },
    core::{PCSTR, PCWSTR},
};

use super::{LATE, LOOKS, mark, now};

/// So often it looks where the thread is.
const OFTEN: Duration = Duration::from_millis(4);
/// When it begins to look, so that it misses little of what turns out to be long.
const SOON: Duration = Duration::from_millis(15);
/// Nobody reads more than that.
const LOOKED: usize = 5000;
const DEEP: usize = 128;
/// So many places are named, those where it was most often.
const PLACES: usize = 4;
/// So many functions of our own are named for each.
const OWN: usize = 14;

/// Watches the thread that calls this. `beat` is when it was free last, in milliseconds since the app began.
pub(super) fn watch(beat: &'static AtomicU64) {
    let mut limits = (0, 0);
    // SAFETY: this asks for the id of the thread that runs now, and for where its stack begins and ends.
    #[allow(unsafe_code)]
    let id = unsafe {
        GetCurrentThreadStackLimits(&raw mut limits.0, &raw mut limits.1);
        GetCurrentThreadId()
    };
    let begun = thread::Builder::new().name("watch".into()).spawn(move || {
        // SAFETY: the id is that of the main thread, which ends with the program.
        #[allow(unsafe_code)]
        let thread = match unsafe { OpenThread(THREAD_GET_CONTEXT | THREAD_SUSPEND_RESUME, false, id) } {
            Ok(thread) => thread,
            Err(error) => return tracing::warn!(%error, "nobody can see where the thread of the windows is"),
        };
        let (mut last, mut seen, mut names) = (0, Vec::new(), HashMap::new());
        loop {
            thread::sleep(OFTEN);
            let free = beat.load(Ordering::Relaxed);
            let stands = |until: u64| Duration::from_millis(until.saturating_sub(last)).saturating_sub(LOOKS);
            if free != last {
                let stood = stands(free);
                if stood > LATE {
                    // This thread has nothing to do with the windows. If it could not look either, nothing in the app ran.
                    let could = stood.saturating_sub(SOON).as_millis() / OFTEN.as_millis();
                    if seen.len() as u128 * 3 < could {
                        mark(&format!(
                            "the computer gave the whole app no time, {} looks instead of {could}",
                            seen.len()
                        ));
                    }
                    if !seen.is_empty() {
                        mark(&places(&seen, &mut names));
                    }
                }
                seen.clear();
                last = free;
            } else if last != 0 && stands(now()) > SOON && seen.len() < LOOKED {
                seen.push(look(thread, limits));
            }
        }
    });
    if let Err(error) = begun {
        tracing::warn!(%error, "nobody watches the thread of the windows");
    }
}

/// Windows reads and writes it only from such an address.
#[repr(C, align(16))]
struct Registers(CONTEXT);

/// Where the thread is, from the function that runs to the one that began it all.
fn look(thread: HANDLE, limits: (usize, usize)) -> Vec<u64> {
    let mut registers = Registers(CONTEXT { ContextFlags: CONTEXT_FULL_AMD64, ..CONTEXT::default() });
    let context = &mut registers.0;
    let (mut found, mut count) = ([0; DEEP], 0);
    // SAFETY: from `SuspendThread` to `ResumeThread` nothing here may wait for the other thread, so nothing takes or
    // gives back memory in between, which would need the lock of the heap. What is read from its stack lies in it.
    #[allow(unsafe_code)]
    unsafe {
        if SuspendThread(thread) == u32::MAX {
            return Vec::new();
        }
        if GetThreadContext(thread, &raw mut *context).is_ok() {
            while count < DEEP && context.Rip != 0 {
                found[count] = context.Rip;
                count += 1;
                let mut base = 0;
                let function = RtlLookupFunctionEntry(context.Rip, &raw mut base, None);
                if !function.is_null() {
                    let (mut data, mut frame) = (null_mut(), 0);
                    let (flags, rip) = (UNW_FLAG_NHANDLER, context.Rip);
                    RtlVirtualUnwind(
                        flags,
                        base,
                        rip,
                        function,
                        &raw mut *context,
                        &raw mut data,
                        &raw mut frame,
                        None,
                    );
                    continue;
                }
                // Only the innermost one may have nothing on the stack but where to go back to.
                let top = context.Rsp as usize;
                if count > 1 || !(limits.0..limits.1.saturating_sub(8)).contains(&top) {
                    break;
                }
                context.Rip = std::ptr::with_exposed_provenance::<u64>(top).read();
                context.Rsp += 8;
            }
        }
        ResumeThread(thread);
    }
    found[..count].to_vec()
}

/// The places where it was most often, each from the inside to the outside.
fn places(seen: &[Vec<u64>], names: &mut HashMap<u64, Vec<Name>>) -> String {
    let mut often: HashMap<String, usize> = HashMap::new();
    for looked in seen {
        *often.entry(place(looked, names)).or_default() += 1;
    }
    let mut often: Vec<_> = often.into_iter().collect();
    often.sort_by(|(one, more), (other, less)| less.cmp(more).then_with(|| one.cmp(other)));
    let lines = often.iter().take(PLACES).map(|(place, count)| format!("\n  {count} of {}: {place}", seen.len()));
    format!("was in the middle of{}", lines.collect::<String>())
}

#[derive(Clone)]
struct Name {
    /// The file of the library, or nothing for our own.
    library: Option<String>,
    function: String,
}

fn place(looked: &[u64], names: &mut HashMap<u64, Vec<Name>>) -> String {
    let mut parts: Vec<Name> = Vec::new();
    let mut own = 0;
    for (depth, address) in looked.iter().enumerate() {
        // All but the innermost say where it goes on, which can already be the next function.
        let address = address - u64::from(depth > 0);
        for name in names.entry(address).or_insert_with(|| names_of(address)).clone() {
            let last = parts.last_mut().filter(|last| last.library.is_some() && last.library == name.library);
            match last {
                // Of a library it is enough to know what was called from outside.
                Some(last) => *last = name,
                None => {
                    own += usize::from(name.library.is_none());
                    parts.push(name);
                }
            }
        }
        if own >= OWN {
            break;
        }
    }
    let words = |name: &Name| match &name.library {
        Some(library) => format!("{library}!{}", name.function),
        None => name.function.clone(),
    };
    parts.iter().map(words).collect::<Vec<_>>().join(" < ")
}

/// More than one if the compiler has put functions into each other.
fn names_of(address: u64) -> Vec<Name> {
    let place = with_exposed_provenance_mut::<c_void>(address as usize);
    let mut names = Vec::new();
    backtrace::resolve(place, |symbol| {
        if let Some(function) = symbol.name() {
            names.push(format!("{function:#}"));
        }
    });
    if let Some((library, file)) = library_of(place) {
        // Windows only has names for what others may call, and gives the closest one for everything else.
        let name = names.pop().filter(|name| begins(library, name) == function_at(address));
        let function = name.unwrap_or_else(|| format!("{:#x}", address - library.0.addr() as u64));
        return vec![Name { library: Some(file), function }];
    }
    // How Rust calls a closure is the same everywhere.
    let says_something =
        |name: &String| !["core::", "std::", "alloc::", "<"].iter().any(|start| name.starts_with(start));
    names.retain(says_something);
    names.into_iter().map(|function| Name { library: None, function }).collect()
}

/// Where the function begins that this is a part of.
fn function_at(address: u64) -> Option<u64> {
    let mut base = 0;
    // SAFETY: the table that this is read from stays for as long as the library is loaded, which it is while the thread is
    // in it, and the libraries of a window stay until the end.
    #[allow(unsafe_code)]
    let function = unsafe { RtlLookupFunctionEntry(address, &raw mut base, None).as_ref() };
    function.map(|function| base + u64::from(function.BeginAddress))
}

/// Where a function that others may call begins.
fn begins(library: HMODULE, name: &str) -> Option<u64> {
    let name = CString::new(name).ok()?;
    // SAFETY: the name ends with a zero, and the library is loaded.
    #[allow(unsafe_code)]
    let function = unsafe { GetProcAddress(library, PCSTR(name.as_ptr().cast())) }?;
    Some((function as *const c_void).addr() as u64)
}

/// The library that the address is in and the name of its file, or nothing if it is in the program itself.
fn library_of(address: *mut c_void) -> Option<(HMODULE, String)> {
    let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    let (mut library, mut program) = (HMODULE::default(), HMODULE::default());
    let mut path = [0; 512];
    // SAFETY: with these flags, Windows takes the name for an address, and only says what is loaded there.
    #[allow(unsafe_code)]
    let length = unsafe {
        GetModuleHandleExW(flags, PCWSTR(address.cast_const().cast()), &raw mut library).ok()?;
        GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, PCWSTR::null(), &raw mut program).ok()?;
        GetModuleFileNameW(Some(library), &mut path)
    };
    if library == program {
        return None;
    }
    let path = String::from_utf16_lossy(&path[..length as usize]);
    Some((library, path.rsplit('\\').next().unwrap_or_default().to_owned()))
}
