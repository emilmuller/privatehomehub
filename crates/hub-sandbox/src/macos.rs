//! Seatbelt, which macOS uses for its own programs and for apps from the App Store.

use std::{ffi::OsString, io, path::Path};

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

pub fn is_possible() -> bool {
    Path::new(SANDBOX_EXEC).exists()
}

pub fn start(program: &Program) -> io::Result<Running> {
    let mut rules = OF_THE_SYSTEM.to_owned();
    let mut command = Command::new(SANDBOX_EXEC);
    let places = program.reads.iter().map(|place| (place, "file-read*"));
    let places = places.chain(program.writes.iter().map(|place| (place, "file-read* file-write*")));
    for (number, (place, what)) in places.enumerate() {
        rules.push_str(&format!("(allow {what} (subpath (param \"PLACE{number}\")))\n"));
        // Seatbelt only knows where things really are, and much of macOS is behind links.
        let mut named = OsString::from(format!("PLACE{number}="));
        named.push(place.canonicalize()?);
        command.arg("-D").arg(named);
    }
    command.arg("-p").arg(rules).arg(&program.file).args(&program.args);
    unix::started(unix::prepared(command, program))
}
