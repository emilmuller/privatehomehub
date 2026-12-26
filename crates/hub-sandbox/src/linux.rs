//! Landlock says which files it can reach, and seccomp takes away the network.

use std::{io, path::Path};

use landlock::{
    ABI, Access, AccessFs, AccessNet, CompatLevel, Compatible, Ruleset, RulesetAttr, RulesetCreated,
    RulesetCreatedAttr, RulesetError, Scope, path_beneath_rules,
};
use seccompiler::{BpfProgram, SeccompAction, SeccompFilter, TargetArch};
use tokio::process::Command;

pub use crate::unix::Child;
use crate::{Program, Running, unix};

/// What programs need to run at all.
const OF_THE_SYSTEM: [&str; 13] = [
    "/usr",
    "/bin",
    "/sbin",
    "/lib",
    "/lib32",
    "/lib64",
    "/etc",
    "/opt",
    "/nix/store",
    "/proc",
    "/sys/devices/system",
    "/var/cache/fontconfig",
    "/dev/urandom",
];
const TO_WRITE: [&str; 3] = ["/dev/null", "/dev/zero", "/dev/shm"];

/// The newest one that this knows. Older systems do what they can of it.
const NEWEST: ABI = ABI::V6;

/// The network, other programs, and ways around Landlock.
const FORBIDDEN: [libc::c_long; 21] = [
    libc::SYS_socket,
    libc::SYS_connect,
    libc::SYS_io_uring_setup,
    libc::SYS_ptrace,
    libc::SYS_process_vm_readv,
    libc::SYS_process_vm_writev,
    libc::SYS_pidfd_getfd,
    libc::SYS_bpf,
    libc::SYS_perf_event_open,
    libc::SYS_userfaultfd,
    libc::SYS_keyctl,
    libc::SYS_add_key,
    libc::SYS_request_key,
    libc::SYS_mount,
    libc::SYS_umount2,
    libc::SYS_move_mount,
    libc::SYS_fsopen,
    libc::SYS_pivot_root,
    libc::SYS_chroot,
    libc::SYS_setns,
    libc::SYS_unshare,
];

pub fn is_possible() -> bool {
    // Without the oldest version of Landlock there is nothing to rely on.
    let ruleset = Ruleset::default().set_compatibility(CompatLevel::HardRequirement);
    let has_landlock = ruleset.handle_access(AccessFs::from_all(ABI::V1)).and_then(Ruleset::create).is_ok();
    has_landlock && without_network().is_ok()
}

/// Landlock can keep nothing in a folder that may be changed, and does not know this computer from others.
pub fn is_possible_for_commands() -> bool {
    false
}

pub fn start(program: &Program) -> io::Result<Running> {
    if program.has_localhost || !program.keeps.is_empty() {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let (mut files, filter) = (Some(files(program).map_err(io::Error::other)?), without_network()?);
    let most_memory = program.most_memory;
    let mut command = Command::new(&program.file);
    command.args(&program.args);
    let mut command = unix::prepared(command, program);
    // SAFETY: Everything is prepared, so only calls to the system are left to do in the new process.
    #[allow(unsafe_code)]
    unsafe {
        command.pre_exec(move || {
            if let Some(most) = most_memory {
                gives_way(most)?;
            }
            let files = files.take().ok_or(io::ErrorKind::Other)?;
            files.restrict_self().map_err(|_| io::ErrorKind::PermissionDenied)?;
            seccompiler::apply_filter(&filter).map_err(|_| io::ErrorKind::PermissionDenied)?;
            Ok(())
        });
    }
    unix::started(command)
}

/// Leaves the rest of the memory and the processor to others, and is the first to go when there is too little of it. Runs in
/// the new process, where nothing may allocate.
#[allow(unsafe_code)]
fn gives_way(most_memory: u64) -> io::Result<()> {
    const LEAST_IMPORTANT: &[u8] = b"1000";
    let most = libc::rlimit { rlim_cur: most_memory, rlim_max: most_memory };
    // SAFETY: These only call the system, with values that live as long as the calls.
    unsafe {
        if libc::setrlimit(libc::RLIMIT_DATA, &raw const most) != 0 {
            return Err(io::Error::last_os_error());
        }
        libc::setpriority(libc::PRIO_PROCESS, 0, 10);
        let file = libc::open(c"/proc/self/oom_score_adj".as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC);
        if file >= 0 {
            libc::write(file, LEAST_IMPORTANT.as_ptr().cast(), LEAST_IMPORTANT.len());
            libc::close(file);
        }
    }
    Ok(())
}

fn files(program: &Program) -> Result<RulesetCreated, RulesetError> {
    let system = OF_THE_SYSTEM.iter().map(Path::new);
    let reads = system.chain(program.reads.iter().map(AsRef::as_ref));
    let writes = TO_WRITE.iter().map(Path::new).chain(program.writes.iter().map(AsRef::as_ref));
    let mut changes = AccessFs::from_all(NEWEST);
    if program.makes_no_links {
        changes.remove(AccessFs::MakeSym);
    }
    Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessFs::from_all(ABI::V1))?
        .set_compatibility(CompatLevel::BestEffort)
        .handle_access(AccessFs::from_all(NEWEST))?
        .handle_access(AccessNet::from_all(NEWEST))?
        .scope(Scope::from_all(NEWEST))?
        .create()?
        .add_rules(path_beneath_rules(reads, AccessFs::from_read(NEWEST)))?
        .add_rules(path_beneath_rules(writes, changes))
}

fn without_network() -> io::Result<BpfProgram> {
    let arch = TargetArch::try_from(std::env::consts::ARCH).map_err(io::Error::other)?;
    let rules = FORBIDDEN.into_iter().map(|call| (call, vec![])).collect();
    let no = SeccompAction::Errno(libc::EACCES as u32);
    let filter = SeccompFilter::new(rules, SeccompAction::Allow, no, arch).map_err(io::Error::other)?;
    BpfProgram::try_from(filter).map_err(io::Error::other)
}
