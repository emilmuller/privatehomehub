//! Lets a program that names its pipes for the whole computer do that in a sandbox, where only pipes of its own are
//! allowed: `\\.\pipe\x` becomes `\\.\pipe\LOCAL\x`. Loading it is enough.
#![cfg(windows)]

use std::{ffi::c_void, ptr};

use windows_sys::{
    Win32::{
        Foundation::{HANDLE, HMODULE, TRUE},
        Security::SECURITY_ATTRIBUTES,
        Storage::FileSystem::{CreateFileA, CreateFileW},
        System::{
            Diagnostics::Debug::{IMAGE_DIRECTORY_ENTRY_IMPORT, IMAGE_NT_HEADERS64},
            LibraryLoader::{GetModuleHandleA, GetModuleHandleW, GetProcAddress},
            Memory::{PAGE_READWRITE, VirtualProtect},
            Pipes::{CreateNamedPipeA, CreateNamedPipeW},
            SystemServices::{DLL_PROCESS_ATTACH, IMAGE_DOS_HEADER, IMAGE_IMPORT_DESCRIPTOR},
        },
    },
    core::BOOL,
};

#[unsafe(no_mangle)]
extern "system" fn DllMain(_: HMODULE, reason: u32, _: *mut c_void) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        // SAFETY: The program itself is loaded for as long as it runs.
        unsafe {
            replace(c"CreateNamedPipeA", create_named_pipe_a as *const c_void);
            replace(c"CreateNamedPipeW", create_named_pipe_w as *const c_void);
            replace(c"CreateFileA", create_file_a as *const c_void);
            replace(c"CreateFileW", create_file_w as *const c_void);
        }
    }
    TRUE
}

/// Lets the program call `new` whenever it would have called this function of Windows.
unsafe fn replace(name: &std::ffi::CStr, new: *const c_void) {
    unsafe {
        let known: Vec<_> = [c"kernel32.dll", c"kernelbase.dll"]
            .into_iter()
            .filter_map(|library| GetProcAddress(GetModuleHandleA(library.as_ptr().cast()), name.as_ptr().cast()))
            .map(|function| function as *const c_void)
            .collect();
        let program = GetModuleHandleW(ptr::null()).cast::<u8>();
        let start = (*program.cast::<IMAGE_DOS_HEADER>()).e_lfanew;
        let about = program.offset(start as isize).cast::<IMAGE_NT_HEADERS64>();
        let imports = (*about).OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IMPORT as usize].VirtualAddress;
        if imports == 0 {
            return;
        }
        let mut library = program.add(imports as usize).cast::<IMAGE_IMPORT_DESCRIPTOR>();
        while (*library).Name != 0 {
            let mut function = program.add((*library).FirstThunk as usize).cast::<*const c_void>();
            while !(*function).is_null() {
                if known.contains(&*function) {
                    let mut before = 0;
                    if VirtualProtect(function.cast(), size_of::<usize>(), PAGE_READWRITE, &mut before) != 0 {
                        *function.cast_mut() = new;
                        VirtualProtect(function.cast(), size_of::<usize>(), before, &mut before);
                    }
                }
                function = function.add(1);
            }
            library = library.add(1);
        }
    }
}

/// The same pipe, only for this sandbox. None when it is no pipe, or already one of those.
fn own<T: Copy + PartialEq + From<u8>>(name: &[T], fold: impl Fn(T) -> T) -> Option<Vec<T>> {
    const PLACES: [&str; 2] = [r"\\.\pipe\", r"\\?\pipe\"];
    let begins = |name: &[T], with: &str| {
        name.len() >= with.len() && name.iter().zip(with.bytes()).all(|(one, other)| fold(*one) == T::from(other))
    };
    let place = PLACES.into_iter().find(|place| begins(name, place))?;
    let rest = &name[place.len()..];
    (!begins(rest, r"local\")).then(|| {
        let place = r"\\.\pipe\LOCAL\".bytes().map(T::from);
        place.chain(rest.iter().copied()).chain([T::from(0)]).collect()
    })
}

unsafe fn until_zero<'a, T: Copy + PartialEq + From<u8>>(name: *const T) -> &'a [T] {
    if name.is_null() {
        return &[];
    }
    unsafe {
        let length = (0..).take_while(|at| *name.add(*at) != T::from(0)).count();
        std::slice::from_raw_parts(name, length)
    }
}

unsafe fn narrow(name: *const u8) -> Option<Vec<u8>> {
    own(unsafe { until_zero(name) }, |letter| letter.to_ascii_lowercase())
}

unsafe fn wide(name: *const u16) -> Option<Vec<u16>> {
    let fold = |letter: u16| u8::try_from(letter).map_or(letter, |letter| letter.to_ascii_lowercase().into());
    own(unsafe { until_zero(name) }, fold)
}

unsafe extern "system" fn create_named_pipe_a(
    name: *const u8, open: u32, mode: u32, most: u32, out: u32, into: u32, wait: u32, security: *const SECURITY_ATTRIBUTES,
) -> HANDLE {
    unsafe {
        let own = narrow(name);
        CreateNamedPipeA(own.as_ref().map_or(name, |own| own.as_ptr()), open, mode, most, out, into, wait, security)
    }
}

unsafe extern "system" fn create_named_pipe_w(
    name: *const u16, open: u32, mode: u32, most: u32, out: u32, into: u32, wait: u32, security: *const SECURITY_ATTRIBUTES,
) -> HANDLE {
    unsafe {
        let own = wide(name);
        CreateNamedPipeW(own.as_ref().map_or(name, |own| own.as_ptr()), open, mode, most, out, into, wait, security)
    }
}

unsafe extern "system" fn create_file_a(
    name: *const u8, access: u32, share: u32, security: *const SECURITY_ATTRIBUTES, how: u32, flags: u32, like: HANDLE,
) -> HANDLE {
    unsafe {
        let own = narrow(name);
        CreateFileA(own.as_ref().map_or(name, |own| own.as_ptr()), access, share, security, how, flags, like)
    }
}

unsafe extern "system" fn create_file_w(
    name: *const u16, access: u32, share: u32, security: *const SECURITY_ATTRIBUTES, how: u32, flags: u32, like: HANDLE,
) -> HANDLE {
    unsafe {
        let own = wide(name);
        CreateFileW(own.as_ref().map_or(name, |own| own.as_ptr()), access, share, security, how, flags, like)
    }
}
