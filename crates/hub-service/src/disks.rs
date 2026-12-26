//! Disks that somebody plugs into a computer with Linux.
//!
//! Windows shows a new disk to everybody. Linux waits until somebody asks for it, and then only that user gets to it. On a
//! small computer without a screen nobody asks, and on one with a desktop the person who sits there gets it. So the
//! installed hub asks itself, through udisks, which is there on almost every system. The rule that [`enter`] of the
//! system leaves for polkit allows that, only for disks that can be unplugged.
//!
//! [`enter`]: crate::enter

use std::{
    fs,
    io::{self, ErrorKind},
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
};

use serde_json::Value;

use crate::{Taken, is_this, system::USER};

/// Where Linux puts disks, in a folder for the user who asked.
const ROOTS: [&str; 2] = ["/media", "/run/media"];

const UDISKS: &str = "org.freedesktop.UDisks2";

/// Makes every disk available that is plugged in and that nobody uses, and says which ones somebody else uses.
pub fn connect_disks() -> Vec<Taken> {
    let disks = look();
    for disk in disks.iter().filter(|disk| disk.places.is_empty()) {
        if let Err(error) = disk.mount() {
            tracing::warn!("The disk {} can't be used: {error}", disk.name);
        }
    }
    disks.iter().filter_map(Disk::taken).collect()
}

/// Makes sure that the hub gets to a folder that it was given on such a disk, and that it can write there. For all other
/// folders, this does nothing.
pub fn take_disk(folder: &Path) -> io::Result<()> {
    let Some(place) = of_the_hub(folder) else { return Ok(()) };
    let disks = look();
    let is_wanted = |disk: &&Disk| {
        disk.places.contains(&place)
            || disk.taken().is_some_and(|taken| taken.place == place)
            || disk.places.is_empty() && disk.names.iter().any(|name| place.ends_with(name))
    };
    let disk = disks.iter().find(is_wanted).ok_or(ErrorKind::NotFound)?;
    if !disk.places.contains(&place) {
        if !disk.places.is_empty() {
            let why = "is in use on the hub's computer. Close it there and try again";
            disk.call("Unmount").map_err(|_| io::Error::other(format!("{} {why}", disk.name)))?;
        }
        disk.mount()?;
    }
    // Other systems than those of Linux know nothing about its users. A disk that was made for Linux belongs to
    // somebody, so the hub only takes one that is empty.
    let is_writable = || rustix::fs::access(&place, rustix::fs::Access::WRITE_OK).is_ok();
    let is_empty = || fs::read_dir(&place).is_ok_and(|all| all.flatten().all(|it| it.file_name() == "lost+found"));
    if !is_writable() && is_empty() {
        disk.call("TakeOwnership")?;
    }
    Ok(())
}

/// The folder of a disk that is for the hub.
fn of_the_hub(folder: &Path) -> Option<PathBuf> {
    let root = ROOTS.into_iter().map(|root| Path::new(root).join(USER)).find(|root| folder.starts_with(root))?;
    match folder.strip_prefix(&root).ok()?.components().next()? {
        Component::Normal(name) => Some(root.join(name)),
        _ => None,
    }
}

#[derive(Debug)]
struct Disk {
    /// What udisks knows it by.
    object: String,
    /// What people call it.
    name: String,
    /// What its folder may be called.
    names: Vec<String>,
    bytes: u64,
    /// Where it is now.
    places: Vec<PathBuf>,
}

impl Disk {
    /// If only the desktop of somebody has it. Whatever is somewhere else belongs to the system.
    fn taken(&self) -> Option<Taken> {
        let [place] = &*self.places else { return None };
        ROOTS.into_iter().find_map(|root| {
            let mut inside = place.strip_prefix(root).ok()?.components();
            let (whose, name) = (inside.next()?.as_os_str(), inside.next()?.as_os_str());
            (whose != USER && inside.next().is_none()).then(|| Taken {
                name: name.to_string_lossy().into_owned(),
                place: [Path::new(root), USER.as_ref(), name.as_ref()].iter().collect(),
                bytes: self.bytes,
            })
        })
    }

    fn mount(&self) -> io::Result<()> {
        self.call("Mount")
    }

    fn call(&self, what: &str) -> io::Result<()> {
        let quietly = ["a{sv}", "1", "auth.no_user_interaction", "b", "true"];
        let interface = format!("{UDISKS}.Filesystem");
        ask(&[&[self.object.as_str(), &interface, what], &quietly[..]].concat()).map(drop)
    }
}

/// All disks with files that can be unplugged. None if there is no udisks, or if this is not the installed hub, which has
/// the only account that may do any of this.
fn look() -> Vec<Disk> {
    if !is_this() {
        return Vec::new();
    }
    let all = ask(&["/org/freedesktop/UDisks2", "org.freedesktop.DBus.ObjectManager", "GetManagedObjects"]);
    all.map(|all| read(&all)).unwrap_or_else(|error| {
        tracing::debug!("There is no list of disks: {error}");
        Vec::new()
    })
}

fn ask(words: &[&str]) -> io::Result<Value> {
    let mut command = Command::new("busctl");
    command.args(["--json=short", "--timeout=60", "call", UDISKS]).args(words);
    let said = command.stdin(Stdio::null()).output()?;
    if !said.status.success() {
        return Err(io::Error::other(String::from_utf8_lossy(&said.stderr).trim().to_owned()));
    }
    // Some answers are empty.
    Ok(serde_json::from_slice(&said.stdout).unwrap_or_default())
}

/// Reads the answer of udisks, in which every value says of which type it is.
fn read(all: &Value) -> Vec<Disk> {
    let objects = all["data"][0].as_object().into_iter().flatten();
    let disks = objects.filter_map(|(object, interfaces)| {
        let block = &interfaces[&*format!("{UDISKS}.Block")];
        let files = interfaces.get(format!("{UDISKS}.Filesystem"))?;
        let is = |name: &str| block[name]["data"].as_bool().unwrap_or_default();
        if is("HintSystem") || is("HintIgnore") || is("ReadOnly") {
            return None;
        }
        let text = |name: &str| block[name]["data"].as_str().filter(|text| !text.is_empty()).map(str::to_owned);
        let names: Vec<String> = ["IdLabel", "IdUUID"].into_iter().filter_map(text).collect();
        Some(Disk {
            object: object.clone(),
            name: names.first().cloned().unwrap_or_else(|| "without a name".into()),
            names,
            bytes: block["Size"]["data"].as_u64().unwrap_or_default(),
            places: files["MountPoints"]["data"].as_array().into_iter().flatten().filter_map(path).collect(),
        })
    });
    disks.collect()
}

/// A path comes as its bytes, with a zero at the end.
fn path(bytes: &Value) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let bytes: Option<Vec<u8>> =
        bytes.as_array()?.iter().map(|byte| byte.as_u64().and_then(|byte| byte.try_into().ok())).collect();
    let mut bytes = bytes?;
    bytes.truncate(bytes.iter().position(|byte| *byte == 0).unwrap_or(bytes.len()));
    Some(std::ffi::OsString::from_vec(bytes).into())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_disks_that_can_be_unplugged_count() {
        let disk = |label: &str, is_system: bool, places: &[&str]| {
            let places: Vec<Vec<u8>> = places.iter().map(|place| [place.as_bytes(), b"\0"].concat()).collect();
            json!({
                "org.freedesktop.UDisks2.Block": {
                    "HintSystem": { "type": "b", "data": is_system },
                    "IdLabel": { "type": "s", "data": label },
                    "IdUUID": { "type": "s", "data": "EFAF-FFD5" },
                    "Size": { "type": "t", "data": 64 },
                },
                "org.freedesktop.UDisks2.Filesystem": { "MountPoints": { "type": "aay", "data": places } },
            })
        };
        let all = json!({ "type": "a{oa{sa{sv}}}", "data": [{
            "/sda1": disk("Our backups", false, &[]),
            "/sdb1": disk("", false, &["/media/pi/EFAF-FFD5"]),
            "/mmcblk0p1": disk("bootfs", false, &["/boot/firmware"]),
            "/nvme0n1p1": disk("Windows", true, &[]),
            "/sdc": { "org.freedesktop.UDisks2.Block": {} },
        }] });
        let mut disks = read(&all);
        disks.sort_by(|a, b| a.object.cmp(&b.object));
        let names: Vec<&str> = disks.iter().map(|disk| &*disk.name).collect();
        assert_eq!(names, ["bootfs", "Our backups", "EFAF-FFD5"]);
        let taken: Vec<Taken> = disks.iter().filter_map(Disk::taken).collect();
        let place = "/media/homehub/EFAF-FFD5".into();
        assert_eq!(taken, [Taken { name: "EFAF-FFD5".into(), place, bytes: 64 }]);
    }

    #[test]
    fn a_folder_on_a_disk_says_which_disk() {
        let of = |folder: &str| of_the_hub(Path::new(folder));
        assert_eq!(of("/media/homehub/Our backups/Private Home Hub"), Some("/media/homehub/Our backups".into()));
        assert_eq!(of("/run/media/homehub/x"), Some("/run/media/homehub/x".into()));
        assert_eq!([of("/media/homehub"), of("/media/pi/x"), of("/srv/backup")], [None, None, None]);
    }
}
