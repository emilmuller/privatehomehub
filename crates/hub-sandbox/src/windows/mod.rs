//! The newest Windows has [environments](environment) for this, and every other one has [containers](container).
#![allow(unsafe_code)]

mod container;
mod environment;

use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    fs::{File, OpenOptions},
    io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr,
    sync::Arc,
};

use windows::{
    Win32::{
        Foundation::{HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation},
        Security::SECURITY_CAPABILITIES,
        Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES},
        System::{
            JobObjects::{
                CreateJobObjectW, JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                JOB_OBJECT_UILIMIT_DESKTOP, JOB_OBJECT_UILIMIT_DISPLAYSETTINGS, JOB_OBJECT_UILIMIT_EXITWINDOWS,
                JOB_OBJECT_UILIMIT_GLOBALATOMS, JOB_OBJECT_UILIMIT_HANDLES, JOB_OBJECT_UILIMIT_READCLIPBOARD,
                JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS, JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
                JOBOBJECT_BASIC_UI_RESTRICTIONS, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOBOBJECTINFOCLASS,
                JobObjectBasicUIRestrictions, JobObjectExtendedLimitInformation, SetInformationJobObject,
                TerminateJobObject,
            },
            Threading::{
                BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
                DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess, INFINITE,
                InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                PROC_THREAD_ATTRIBUTE_JOB_LIST, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, PROCESS_INFORMATION,
                STARTF_USESTDHANDLES, STARTUPINFOEXW, STARTUPINFOW, UpdateProcThreadAttribute, WaitForSingleObject,
            },
        },
    },
    core::{HSTRING, PWSTR, Result},
};

use self::{container::Container, environment::Environment};
use crate::{Program, Running};

pub fn is_possible() -> bool {
    environment::is_possible() || container::is_possible()
}

pub fn is_possible_for_commands() -> bool {
    environment::is_possible()
}

/// What keeps a program from everything else.
enum Walls {
    Environment(Environment),
    Container(Container),
}

pub struct Child {
    /// Has everything in it that the program starts, and ends all of that when it is closed.
    job: OwnedHandle,
    process: Arc<OwnedHandle>,
    /// Go last, when nothing runs in them any more.
    _walls: Walls,
    _held: Vec<File>,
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

/// Where something really is.
fn real(place: &Path) -> io::Result<PathBuf> {
    let real = place.canonicalize()?;
    // Not every part of Windows understands this way to write it, which `canonicalize` prefers.
    let short =
        real.to_str().and_then(|path| path.strip_prefix(r"\\?\")).filter(|path| path.as_bytes().get(1) == Some(&b':'));
    Ok(short.map(PathBuf::from).unwrap_or(real))
}

/// Windows moves no folder in which somebody has something open. So nobody can take away the folder around something that
/// stays as it is, and put another one there.
fn hold(place: &Path) -> io::Result<File> {
    let mut open = OpenOptions::new();
    open.access_mode(FILE_READ_ATTRIBUTES.0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0).open(place)
}

pub fn start(program: &Program) -> io::Result<Running> {
    let real_ones = |places: &[PathBuf]| places.iter().map(|place| real(place)).collect::<io::Result<Vec<_>>>();
    let program = &Program {
        file: real(&program.file)?,
        folder: real(&program.folder)?,
        reads: real_ones(&program.reads)?,
        writes: real_ones(&program.writes)?,
        keeps: real_ones(&program.keeps)?,
        ..program.clone()
    };
    let walls = match environment::is_possible() {
        true => Walls::Environment(Environment::new(program)?),
        // It could not keep what it has to keep.
        false if program.has_localhost || !program.keeps.is_empty() => {
            return Err(io::ErrorKind::Unsupported.into());
        }
        false => Walls::Container(Container::new(program)?),
    };
    let held = program.keeps.iter().map(|place| hold(place)).collect::<io::Result<_>>()?;
    let job = job(&walls, program.most_memory)?;
    let (its_stdin, stdin) = match program.has_stdin {
        true => io::pipe().map(|(its, ours)| (OwnedHandle::from(its), Some(OwnedHandle::from(ours))))?,
        false => (File::open("NUL")?.into(), None),
    };
    let (stdout, its_stdout) = io::pipe()?;
    let (stderr, its_stderr) = io::pipe()?;
    let its = [its_stdin, OwnedHandle::from(its_stdout), OwnedHandle::from(its_stderr)];
    let process = create(program, &walls, &job, &its)?;
    let file = |handle: OwnedHandle| tokio::fs::File::from_std(handle.into());
    Ok(Running {
        stdin: stdin.map(|stdin| Box::new(file(stdin)) as _),
        stdout: Some(Box::new(file(stdout.into())) as _),
        stderr: Some(Box::new(file(stderr.into())) as _),
        child: Child { job, process: Arc::new(process), _walls: walls, _held: held, is_stopped: false },
    })
}

fn raw(handle: &OwnedHandle) -> HANDLE {
    HANDLE(handle.as_raw_handle())
}

/// `ProcThreadAttributeSecurityEnvironment`, as something that is given to Windows.
const PROC_THREAD_ATTRIBUTE_SECURITY_ENVIRONMENT: u32 = 35 | 0x0002_0000;

fn create(program: &Program, walls: &Walls, job: &OwnedHandle, its: &[OwnedHandle; 3]) -> io::Result<OwnedHandle> {
    let its = its.each_ref().map(raw);
    let mut capabilities = SECURITY_CAPABILITIES::default();
    let mut capability;
    let (kind, value, length) = match walls {
        Walls::Environment(environment) => {
            let handle: *const HANDLE = environment.raw();
            (PROC_THREAD_ATTRIBUTE_SECURITY_ENVIRONMENT, handle.cast(), size_of::<HANDLE>())
        }
        Walls::Container(container) => {
            (capabilities.AppContainerSid, capability) = container.raw();
            (capabilities.Capabilities, capabilities.CapabilityCount) = (&raw mut capability, 1);
            (PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, (&raw const capabilities).cast(), size_of_val(&capabilities))
        }
    };
    let jobs = [raw(job)];
    let mut variables = variables(&program.envs);
    let (file, mut line) = match walls {
        Walls::Environment(_) => (Path::new(&root()).join(r"System32\cmd.exe"), through_cmd(program, &mut variables)?),
        Walls::Container(_) => (program.file.clone(), command_line(program)),
    };
    let (file, folder) = (HSTRING::from(file.as_os_str()), HSTRING::from(program.folder.as_os_str()));
    let variables = written(&variables);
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
            set(kind, value, length)?;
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
                Some(variables.as_ptr().cast()),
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

fn job(walls: &Walls, most_memory: Option<u64>) -> Result<OwnedHandle> {
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if let Some(most) = most_memory {
        limits.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_JOB_MEMORY;
        limits.JobMemoryLimit = usize::try_from(most).unwrap_or(usize::MAX);
    }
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
    // An environment brings its own.
    if let Walls::Container(_) = walls {
        set(&job, JobObjectBasicUIRestrictions, &others)?;
    }
    Ok(job)
}

/// Windows gives a program in an environment other folders for temporary files, which nobody makes. So the right ones are
/// set again from the inside, and only then does the program begin.
fn through_cmd(program: &Program, variables: &mut Variables) -> io::Result<Vec<u16>> {
    /// cmd cuts what is longer.
    const LONGEST: usize = 8000;
    let args = joined(&program.args);
    if args.len() + program.file.as_os_str().len() > LONGEST {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "The command line is too long"));
    }
    // What stands between these marks is put in last, so nothing in it means anything to cmd. Only the quotes around the
    // program tell it where its name ends.
    let mut all = String::from("cmd.exe /v:on /d /c ");
    for name in ["TEMP", "TMP", "LOCALAPPDATA"] {
        let Some((_, value)) = variables.get(OsStr::new(name)).cloned() else { continue };
        let again = format!("SANDBOX_{name}");
        all.push_str(&format!("set {name}=!{again}!&&"));
        variables.insert(OsString::from(&again), (again.into(), value));
    }
    all.push_str("!SANDBOX_PROGRAM!");
    let mut file = OsString::from("\"");
    file.push(&program.file);
    file.push("\"");
    variables.insert("SANDBOX_PROGRAM".into(), ("SANDBOX_PROGRAM".into(), file));
    if !args.is_empty() {
        all.push_str(" !SANDBOX_ARGS!");
        variables.insert("SANDBOX_ARGS".into(), ("SANDBOX_ARGS".into(), OsString::from_wide(&args)));
    }
    Ok(all.encode_utf16().chain([0]).collect())
}

/// By their names in capitals, because Windows does not care, but some programs do.
type Variables = BTreeMap<OsString, (OsString, OsString)>;

fn root() -> OsString {
    std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())
}

/// What every program of Windows expects, and what this one was given.
fn variables(own: &[(OsString, OsString)]) -> Variables {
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
    let mut path = root();
    path.push(r"\System32;");
    path.push(root());
    let usual = USUAL.into_iter().filter_map(|name| Some((name.into(), std::env::var_os(name)?)));
    let all = usual.chain([("PATH".into(), path)]).chain(own.iter().cloned());
    all.map(|(name, value)| (name.to_ascii_uppercase(), (name, value))).collect()
}

/// Each as `name=value`, in order, with nothing at the end.
fn written(variables: &Variables) -> Vec<u16> {
    let mut block = Vec::new();
    for (name, value) in variables.values() {
        block.extend(name.encode_wide().chain([u16::from(b'=')]).chain(value.encode_wide()).chain([0]));
    }
    block.push(0);
    block
}

fn command_line(program: &Program) -> Vec<u16> {
    let mut line = joined(&[&[program.file.clone().into_os_string()], &program.args[..]].concat());
    line.push(0);
    line
}

fn joined(parts: &[OsString]) -> Vec<u16> {
    let mut line = Vec::new();
    for (at, part) in parts.iter().enumerate() {
        if at > 0 {
            line.push(u16::from(b' '));
        }
        quote(part, &mut line);
    }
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
        let args = vec!["/c".into(), r#"say "hi"\"#.into(), "".into()];
        let program = Program { file: r"C:\a b\p.exe".into(), args, ..Program::default() };
        let line = String::from_utf16(&command_line(&program)).unwrap();
        assert_eq!(line, "\"C:\\a b\\p.exe\" /c \"say \\\"hi\\\"\\\\\" \"\"\0");
    }
}
