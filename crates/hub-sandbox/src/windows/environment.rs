//! A process security environment, which Windows 11 has for AI agents since August 2026. What a program in it may reach
//! is said once, when it starts. It changes nothing about the files themselves, and a program in it can use the network of
//! this computer alone, where a proxy decides what else it reaches.
//!
//! The documentation of the functions and of what they are given is in <https://github.com/microsoft/mxc>, which does the
//! same as this, but reports to Microsoft how it is used.

use std::{
    ffi::c_void,
    io,
    path::{Path, PathBuf},
    sync::LazyLock,
};

use flatbuffers::{FlatBufferBuilder, ForwardsUOffset, TableFinishedWIPOffset, Vector, WIPOffset};
use windows::{
    Win32::{
        Foundation::{FreeLibrary, HANDLE},
        System::{
            JobObjects::{
                JOB_OBJECT_UILIMIT_DESKTOP, JOB_OBJECT_UILIMIT_DISPLAYSETTINGS, JOB_OBJECT_UILIMIT_EXITWINDOWS,
                JOB_OBJECT_UILIMIT_READCLIPBOARD, JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS,
                JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
            },
            LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
        },
    },
    core::{HRESULT, PCSTR, s, w},
};

use crate::{Network, Program};

type Create = unsafe extern "system" fn(*const c_void, u32, u32, *mut HANDLE) -> HRESULT;
type Close = unsafe extern "system" fn(HANDLE);
type Support = unsafe extern "system" fn(*mut u64) -> HRESULT;

/// What `Support` has to say: files can be kept out of a folder, folders can be listed without being read, and programs
/// on this computer can be reached.
const NEEDED: u64 = 0b1101;

#[derive(Clone, Copy)]
struct Functions {
    create: Create,
    close: Close,
}

/// Nothing on an older Windows.
static FUNCTIONS: LazyLock<Option<Functions>> = LazyLock::new(|| {
    // SAFETY: These are the types of the functions, and the library stays loaded as long as one of them is used.
    unsafe {
        let library = LoadLibraryExW(w!("processmodel.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let find = |name: PCSTR| GetProcAddress(library, name);
        let functions = || {
            let support: Support = std::mem::transmute(find(s!("QueryProcessSecurityEnvironmentSupport"))?);
            let mut supported = 0;
            support(&mut supported).ok().ok()?;
            (supported & NEEDED == NEEDED).then_some(())?;
            Some(Functions {
                create: std::mem::transmute::<_, Create>(find(s!("CreateProcessSecurityEnvironment"))?),
                close: std::mem::transmute::<_, Close>(find(s!("CloseProcessSecurityEnvironment"))?),
            })
        };
        let functions = functions();
        if functions.is_none() {
            let _ = FreeLibrary(library);
        }
        functions
    }
});

/// Whether this Windows has it, and has it turned on.
pub fn is_possible() -> bool {
    static IS_POSSIBLE: LazyLock<bool> =
        LazyLock::new(|| FUNCTIONS.is_some() && Environment::new(&Program::default()).is_ok());
    *IS_POSSIBLE
}

/// Has to be there for as long as something runs in it.
pub struct Environment {
    handle: HANDLE,
    close: Close,
}

// SAFETY: It is only a number that Windows gives a meaning, the same in every thread.
unsafe impl Send for Environment {}

impl Environment {
    /// The places of the program have to be the real ones.
    pub fn new(program: &Program) -> io::Result<Self> {
        let Functions { create, close } = FUNCTIONS.ok_or(io::ErrorKind::Unsupported)?;
        let rules = rules(program);
        let mut handle = HANDLE::default();
        // SAFETY: The rules are as long as it says.
        unsafe { create(rules.as_ptr().cast(), rules.len() as u32, 0, &mut handle) }.ok()?;
        Ok(Self { handle, close })
    }

    pub fn raw(&self) -> &HANDLE {
        &self.handle
    }
}

impl Drop for Environment {
    fn drop(&mut self) {
        // SAFETY: It was opened once, and is closed once.
        unsafe { (self.close)(self.handle) };
    }
}

/// Every folder on the way to one of these. Many tools go through them all, to find out where something really is or
/// whether a project begins further up. They see what lies there, but cannot read it.
fn on_the_way(places: &[&PathBuf]) -> Vec<PathBuf> {
    let mut all: Vec<_> = places.iter().flat_map(|place| place.ancestors().skip(1)).collect();
    all.sort();
    all.dedup();
    // What is said twice about a place counts in the stricter way, and then nothing there could be read.
    all.retain(|folder| !lies_in_one_of(folder, places));
    all.into_iter().map(ToOwned::to_owned).collect()
}

/// Without what lies in another one of them.
fn outermost(places: &[PathBuf]) -> Vec<&PathBuf> {
    let mut all: Vec<_> = places.iter().collect();
    // Whatever a folder contains comes right after it.
    all.sort();
    all.dedup_by(|place, before| place.starts_with(before));
    all
}

fn lies_in_one_of(place: &Path, folders: &[&PathBuf]) -> bool {
    folders.iter().any(|folder| place.starts_with(folder))
}

type Table = WIPOffset<TableFinishedWIPOffset>;
type List<'a, T> = WIPOffset<Vector<'a, ForwardsUOffset<T>>>;

/// The slots of a table lie two bytes apart, after its own length and that of what it describes.
const fn slot(number: u16) -> u16 {
    4 + 2 * number
}

/// What Windows calls the specification, see `ProcessSecurityEnvironment.fbs`. The numbers are those of the fields there.
fn rules(program: &Program) -> Vec<u8> {
    let rules = &mut FlatBufferBuilder::new();
    let capabilities = match program.network.is_some() {
        true => "registryRead,internetClient,networkLoopback",
        false => "registryRead",
    };
    let capabilities = rules.create_string(capabilities);
    let (reads, writes) = (outermost(&program.reads), outermost(&program.writes));
    let lists = paths(rules, on_the_way(&[&reads[..], &writes].concat()));
    let reads = paths(rules, reads.into_iter().filter(|place| !lies_in_one_of(place, &writes)).chain(&program.keeps));
    let writes = paths(rules, writes);
    let network = network(rules, program.network.as_ref());
    let limits = JOB_OBJECT_UILIMIT_DESKTOP
        | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
        | JOB_OBJECT_UILIMIT_EXITWINDOWS
        | JOB_OBJECT_UILIMIT_READCLIPBOARD
        | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
        | JOB_OBJECT_UILIMIT_WRITECLIPBOARD;
    /// The first one that lets folders be listed is 1.1. Two numbers with 16 bits each, the first one first.
    const VERSION: u32 = 1 | 1 << 16;
    /// Nobody can click for the person or type for them.
    const NO_INPUT_FOR_OTHERS: u64 = 0x200;
    let table = rules.start_table();
    rules.push_slot_always(slot(3), u64::from(limits.0) | NO_INPUT_FOR_OTHERS);
    rules.push_slot_always(slot(0), VERSION);
    rules.push_slot_always(slot(1), capabilities);
    for (number, places) in [(4, writes), (5, reads), (8, lists)] {
        if let Some(places) = places {
            rules.push_slot_always(slot(number), places);
        }
    }
    rules.push_slot_always(slot(7), network);
    let table = rules.end_table(table);
    rules.finish(table, Some("PSEC"));
    rules.finished_data().to_vec()
}

fn paths<'a>(
    rules: &mut FlatBufferBuilder<'a>,
    places: impl IntoIterator<Item = impl AsRef<Path>>,
) -> Option<List<'a, &'a str>> {
    let places: Vec<_> =
        places.into_iter().map(|place| rules.create_string(&place.as_ref().to_string_lossy())).collect();
    (!places.is_empty()).then(|| rules.create_vector(&places))
}

/// Nothing, or only this computer.
fn network(rules: &mut FlatBufferBuilder, network: Option<&Network>) -> Table {
    let ports = network.map(|network| &network.ports[..]).filter(|ports| !ports.is_empty());
    let here = ports.map(|ports| {
        let places = [("127.0.0.0", 8_u8), ("::1", 128)].map(|(address, length)| {
            let address = rules.create_string(address);
            let subnet = table(rules, |rules| {
                rules.push_slot_always(slot(0), address);
                rules.push_slot_always(slot(1), length);
            });
            table(rules, |rules| rules.push_slot_always(slot(0), subnet))
        });
        let places = rules.create_vector(&places);
        let ports: Vec<_> =
            ports.iter().map(|port| table(rules, |rules| rules.push_slot_always(slot(1), *port))).collect();
        let ports = rules.create_vector(&ports);
        let rule = table(rules, |rules| {
            rules.push_slot_always(slot(0), places);
            rules.push_slot_always(slot(1), ports);
        });
        rules.create_vector(&[rule])
    });
    let out = table(rules, |rules| {
        if let Some(here) = here {
            rules.push_slot_always(slot(1), here);
        }
    });
    // Together with the capability, this lets the two find each other on this computer, whoever of them has the server.
    let peer = network.map(|_| rules.create_string("PrivateHomeHub"));
    table(rules, |rules| {
        rules.push_slot_always(slot(1), out);
        if let Some(peer) = peer {
            rules.push_slot_always(slot(2), peer);
        }
    })
}

fn table(rules: &mut FlatBufferBuilder, fill: impl FnOnce(&mut FlatBufferBuilder)) -> Table {
    let begun = rules.start_table();
    fill(rules);
    rules.end_table(begun)
}
