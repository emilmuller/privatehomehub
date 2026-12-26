//! Seatbelt, which macOS uses for its own programs and for apps from the App Store.

use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
};

use tokio::process::Command;

pub use crate::unix::Child;
use crate::{Program, Running, unix};

const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

/// What programs need to run at all. Nothing of the person is in it.
const OF_THE_SYSTEM: &str = r#"(version 1)
(deny default)
(allow process-exec* process-fork)
(allow process-info* signal (target same-sandbox))
(allow sysctl-read)
(allow ipc-posix-sem ipc-posix-shm*)
(allow mach-lookup
    (global-name "com.apple.system.opendirectoryd.libinfo")
    (global-name "com.apple.system.logger")
    (global-name "com.apple.fonts")
    (global-name "com.apple.FontObjectsServer"))
(allow file-read-metadata file-test-existence)
(allow file-read*
    (literal "/")
    (subpath "/usr") (subpath "/bin") (subpath "/sbin") (subpath "/System") (subpath "/Library/Fonts")
    (subpath "/Library/Frameworks") (subpath "/Library/Apple") (subpath "/private/etc")
    (subpath "/private/var/db/dyld") (subpath "/private/var/db/timezone")
    (literal "/dev/urandom") (literal "/dev/random") (literal "/dev/zero"))
(allow file-read* file-write-data file-ioctl (literal "/dev/null"))
"#;

/// All servers on this computer, in both directions. Besides, what tools for developers need: terminals, and to know whom to trust on the
/// internet.
const FOR_COMMANDS: &str = r#"(allow network-bind network-inbound (local ip "localhost:*"))
(allow network-outbound (remote ip "localhost:*"))
(allow system-socket)
(allow pseudo-tty)
(allow file-read* file-write* file-ioctl (literal "/dev/ptmx") (literal "/dev/tty") (regex #"^/dev/ttys[0-9]+"))
(allow file-read* file-write* (subpath "/dev/fd") (literal "/dev/stdin") (literal "/dev/stdout") (literal "/dev/stderr"))
(allow file-read* file-write-data file-ioctl (literal "/dev/dtracehelper") (literal "/dev/zero"))
(allow file-read* (subpath "/Library/Preferences") (subpath "/private/var/db") (literal "/dev/autofs_nowait"))
(allow file-map-executable)
(allow sysctl-write (sysctl-name "kern.grade_cputype"))
(allow iokit-open (iokit-registry-entry-class "RootDomainUserClient"))
(allow system-fsctl)
(allow mach-lookup
    (global-name "com.apple.PowerManagement.control")
    (global-name "com.apple.SecurityServer")
    (global-name "com.apple.SystemConfiguration.DNSConfiguration")
    (global-name "com.apple.SystemConfiguration.configd")
    (global-name "com.apple.bsd.dirhelper")
    (global-name "com.apple.diagnosticd")
    (global-name "com.apple.logd")
    (global-name "com.apple.networkd")
    (global-name "com.apple.ocspd")
    (global-name "com.apple.secinitd")
    (global-name "com.apple.system.DirectoryService.libinfo_v1")
    (global-name "com.apple.system.notification_center")
    (global-name "com.apple.system.opendirectoryd.membership")
    (global-name "com.apple.trustd")
    (global-name "com.apple.trustd.agent"))
"#;

pub fn is_possible() -> bool {
    Path::new(SANDBOX_EXEC).exists()
}

pub fn is_possible_for_commands() -> bool {
    is_possible()
}

pub fn start(program: &Program) -> io::Result<Running> {
    let mut rules = OF_THE_SYSTEM.to_owned();
    let mut command = match program.most_memory {
        Some(_) => {
            let mut command = Command::new("/usr/bin/nice");
            command.args(["-n", "10", SANDBOX_EXEC]);
            command
        }
        None => Command::new(SANDBOX_EXEC),
    };
    if program.has_localhost {
        rules.push_str(FOR_COMMANDS);
    }
    const CHANGES: &str = "allow file-read* file-write*";
    let everything = |places: &[PathBuf], what| places.iter().map(|place| (place.clone(), what, "subpath")).collect();
    let mut places: Vec<_> = everything(&program.reads, "allow file-read*");
    places.extend(everything(&program.writes, CHANGES));
    // The last rule about something counts. Nobody can take away the folder around it either, and put another one there.
    places.extend(everything(&program.keeps, "deny file-write*"));
    let around = program.keeps.iter().filter_map(|place| place.parent());
    places.extend(around.map(|folder| (folder.to_owned(), "deny file-write-unlink", "literal")));
    for (number, (place, what, how)) in places.into_iter().enumerate() {
        let here = format!("({how} (param \"PLACE{number}\"))");
        rules.push_str(&format!("({what} {here})\n"));
        if what == CHANGES && program.has_localhost {
            // How its programs talk to each other.
            rules.push_str(&format!(
                "(allow network-bind network-inbound (local unix-socket {here}))\n\
                 (allow network-outbound (remote unix-socket {here}))\n"
            ));
        }
        // Seatbelt only knows where things really are, and much of macOS is behind links.
        let mut named = OsString::from(format!("PLACE{number}="));
        named.push(place.canonicalize()?);
        command.arg("-D").arg(named);
    }
    if program.makes_no_links {
        rules.push_str("(deny file-write-create (vnode-type SYMLINK))\n");
    }
    command.arg("-p").arg(rules).arg(&program.file).args(&program.args);
    unix::started(unix::prepared(command, program))
}
