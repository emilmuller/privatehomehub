use std::{
    fs::{File, OpenOptions},
    io::{self, BufReader, Write},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

use tokio::net::windows::named_pipe::ServerOptions;
use windows::{
    Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            BusTypeMmc, BusTypeSd, BusTypeUsb, FILE_SHARE_READ, FILE_SHARE_WRITE, FindFirstVolumeW, FindNextVolumeW,
            FindVolumeClose, GetVolumePathNamesForVolumeNameW, SECURITY_IDENTIFICATION, STORAGE_BUS_TYPE,
        },
        System::{
            IO::DeviceIoControl,
            Ioctl::{
                FSCTL_DISMOUNT_VOLUME, FSCTL_LOCK_VOLUME, IOCTL_DISK_DELETE_DRIVE_LAYOUT,
                IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, IOCTL_DISK_UPDATE_PROPERTIES, IOCTL_STORAGE_GET_DEVICE_NUMBER,
                IOCTL_STORAGE_QUERY_PROPERTY,
            },
        },
    },
    core::HSTRING,
};

use super::{Disk, Says, WRITE_DISK, Writing, copy::copy, listen};
use crate::{Error, Result, hub::refused};

/// Windows counts disks from 0 and uses numbers again, so nobody has more than this.
const MOST: u32 = 64;
/// The image is for disks whose sectors have this size.
const SECTOR: u32 = 512;
/// Some sticks say that they are built in, like a hard disk in a case. Those are mostly bigger.
const BIGGEST_STICK: u64 = 300_000_000_000;

pub fn disks() -> Vec<Disk> {
    let volumes = volumes();
    let all = (0..MOST).filter_map(|number| look(number, &volumes));
    all.filter(|found| found.is_offered).map(|found| found.disk).collect()
}

struct Found {
    disk: Disk,
    /// It is a card or a stick.
    is_offered: bool,
}

fn look(number: u32, volumes: &[Volume]) -> Option<Found> {
    let file = open(&path(number), 0).ok()?;
    // `DISK_GEOMETRY_EX`.
    let mut geometry = [0; 256];
    control(&file, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[], &mut geometry).ok()?;
    let (sector, size) = (u32_at(&geometry, 20), u64::from_le_bytes(geometry[24..32].try_into().ok()?));
    // `STORAGE_PROPERTY_QUERY` with zeros asks for a `STORAGE_DEVICE_DESCRIPTOR`.
    let mut about = [0; 1024];
    control(&file, IOCTL_STORAGE_QUERY_PROPERTY, &[0; 12], &mut about).ok()?;
    let (is_removable, bus) = (about[10] != 0, STORAGE_BUS_TYPE(u32_at(&about, 28) as i32));
    let words = [12, 16].map(|at| text(&about, u32_at(&about, at)));
    let name = words.iter().filter(|word| !word.is_empty()).cloned().collect::<Vec<_>>().join(" ");
    let places: Vec<PathBuf> =
        volumes.iter().filter(|volume| volume.disk == number).flat_map(|volume| volume.places.clone()).collect();
    let system = std::env::var_os("SystemDrive").map(PathBuf::from);
    let has_windows = system.is_none_or(|system| places.iter().any(|place| place.starts_with(&system)));
    let is_card = [BusTypeSd, BusTypeMmc].contains(&bus) && is_removable;
    let is_stick = bus == BusTypeUsb && (is_removable || size <= BIGGEST_STICK);
    let is_offered = (is_card || is_stick) && sector == SECTOR && size > 0 && !has_windows;
    Some(Found { disk: Disk { number, name, size, places }, is_offered })
}

/// A part of a disk that Windows has given a name.
struct Volume {
    /// Such as `\\?\Volume{…}`.
    name: String,
    disk: u32,
    places: Vec<PathBuf>,
}

fn volumes() -> Vec<Volume> {
    names_of_volumes()
        .into_iter()
        .filter_map(|name| {
            // With a slash, this would be the folder that is on it.
            let open = open(name.trim_end_matches('\\'), 0).ok()?;
            let mut number = [0; 12];
            control(&open, IOCTL_STORAGE_GET_DEVICE_NUMBER, &[], &mut number).ok()?;
            Some(Volume { disk: u32_at(&number, 4), places: places(&name), name })
        })
        .collect()
}

fn names_of_volumes() -> Vec<String> {
    let mut names = Vec::new();
    let mut name = [0; 260];
    // SAFETY: Windows writes no more than fits, and the search ends before this does.
    #[allow(unsafe_code)]
    unsafe {
        let Ok(search) = FindFirstVolumeW(&mut name) else { return names };
        loop {
            names.extend(words(&name).next());
            if FindNextVolumeW(search, &mut name).is_err() {
                break;
            }
        }
        let _ = FindVolumeClose(search);
    }
    names
}

/// The letters and folders under which a volume is.
fn places(volume: &str) -> Vec<PathBuf> {
    let (mut all, mut length) = ([0; 1024], 0);
    // SAFETY: the name lives until after the call, and Windows writes no more than fits.
    #[allow(unsafe_code)]
    let found = unsafe { GetVolumePathNamesForVolumeNameW(&HSTRING::from(volume), Some(&mut all), &mut length) };
    if found.is_err() { Vec::new() } else { words(&all).map(PathBuf::from).collect() }
}

/// Texts that end with a zero, until there is an empty one.
fn words(all: &[u16]) -> impl Iterator<Item = String> {
    all.split(|letter| *letter == 0).take_while(|word| !word.is_empty()).map(String::from_utf16_lossy)
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    bytes.get(at..at + 4).map_or(0, |bytes| u32::from_le_bytes(bytes.try_into().expect("four of them")))
}

/// The text that begins there. Nothing if it says that there is none.
fn text(bytes: &[u8], at: u32) -> String {
    let Some(text) = bytes.get(at as usize..).filter(|_| at != 0) else { return String::new() };
    let end = text.iter().position(|byte| *byte == 0).unwrap_or(text.len());
    String::from_utf8_lossy(&text[..end]).trim().to_owned()
}

fn path(number: u32) -> String {
    format!(r"\\.\PhysicalDrive{number}")
}

/// `rights` can be none at all, which everybody has. That is enough to ask what something is.
fn open(path: &str, rights: u32) -> io::Result<File> {
    let all = (FILE_SHARE_READ | FILE_SHARE_WRITE).0;
    OpenOptions::new().access_mode(rights).share_mode(all).open(path)
}

const READ_AND_WRITE: u32 = 0xC000_0000;

/// Asks a disk or a volume something, or tells it to do something.
fn control(file: &File, what: u32, asked: &[u8], answer: &mut [u8]) -> io::Result<()> {
    let mut length = 0;
    // SAFETY: both pieces of memory live until after the call, and Windows knows how long they are.
    #[allow(unsafe_code)]
    unsafe {
        DeviceIoControl(
            HANDLE(file.as_raw_handle()),
            what,
            (!asked.is_empty()).then_some(asked.as_ptr().cast()),
            asked.len() as u32,
            (!answer.is_empty()).then_some(answer.as_mut_ptr().cast()),
            answer.len() as u32,
            Some(&mut length),
            None,
        )
        .map_err(|_| io::Error::last_os_error())
    }
}

/// Starts this program again with the rights of an administrator, and hears through a pipe how it goes.
pub async fn write_as_administrator(image: &Path, disk: &Disk, heard: impl Fn(Writing) + Send + Sync) -> Result<()> {
    let pipe_name = format!(r"\\.\pipe\private-home-hub-{}", uuid::Uuid::new_v4());
    let mut options = ServerOptions::new();
    options.first_pipe_instance(true).max_instances(1).access_outbound(false).reject_remote_clients(true);
    let pipe = options.create(&pipe_name)?;
    let connected = tokio::spawn(async move { pipe.connect().await.map(|()| pipe) });
    let image =
        image.to_str().ok_or_else(|| Error::NotSuited("the path of the file isn't readable".into()))?.to_owned();
    let (number, size) = (disk.number.to_string(), disk.size.to_string());
    // Waits for whoever sits at the computer.
    let writer = tokio::task::spawn_blocking(move || {
        let this = std::env::current_exe()?;
        hub_service::start_as_administrator(&this, &[WRITE_DISK, &pipe_name, &number, &size, &image]).map_err(refused)
    });
    let writer = writer.await.map_err(io::Error::other)??;
    let mut ended = tokio::task::spawn_blocking(move || writer.wait());
    tokio::select! {
        biased;
        pipe = connected => {
            listen(tokio::io::BufReader::new(pipe.map_err(io::Error::other)??), &heard).await
        }
        _ = &mut ended => Err(Error::Hub("the program that writes the disk ended without an answer".into())),
    }
}

/// What that program does.
pub fn write_for_app(asked: &[String]) -> io::Result<()> {
    let [pipe, number, size, image] = asked else { return Err(io::ErrorKind::InvalidInput.into()) };
    // Whoever made the pipe may know who this is, but not act as an administrator.
    let pipe = OpenOptions::new().write(true).security_qos_flags(SECURITY_IDENTIFICATION.0).open(pipe)?;
    let mut say = |says: Says| -> io::Result<()> {
        let mut line = serde_json::to_vec(&says).map_err(io::Error::other)?;
        line.push(b'\n');
        (&pipe).write_all(&line)
    };
    let (number, size) = (number.parse::<u32>(), size.parse::<u64>());
    let (Ok(number), Ok(size)) = (number, size) else { return Err(io::ErrorKind::InvalidInput.into()) };
    // Somebody could have swapped it for another one since the app has looked.
    let written = match disks().into_iter().find(|disk| disk.number == number && disk.size == size) {
        Some(disk) => replace(Path::new(image), &disk, &mut say),
        None => Err(io::Error::other("it isn't in this computer any more")),
    };
    say(match written {
        Ok(()) => Says::Done,
        Err(error) => Says::Failed(error.to_string()),
    })
}

/// Writes an image over everything on a disk.
fn replace(image: &Path, disk: &Disk, heard: impl FnMut(Says) -> io::Result<()>) -> io::Result<()> {
    // While somebody else uses it, Windows lets nobody write there. These stay locked until the end.
    let _locked: Vec<File> =
        volumes().iter().filter(|volume| volume.disk == disk.number).map(lock).collect::<io::Result<_>>()?;
    let to = open(&path(disk.number), READ_AND_WRITE)?;
    control(&to, IOCTL_DISK_DELETE_DRIVE_LAYOUT, &[], &mut [])?;
    copy(image, &mut &to, disk.size, heard)?;
    // So that what is on it now shows up.
    control(&to, IOCTL_DISK_UPDATE_PROPERTIES, &[], &mut [])
}

/// Takes a volume away from everybody else.
fn lock(volume: &Volume) -> io::Result<File> {
    let file = open(volume.name.trim_end_matches('\\'), READ_AND_WRITE)?;
    let mut tries = 0;
    while let Err(error) = control(&file, FSCTL_LOCK_VOLUME, &[], &mut []) {
        // File Explorer and programs against viruses look at a new disk for a moment.
        tries += 1;
        if tries == 20 {
            tracing::warn!(%error, "a volume can't be locked");
            return Err(io::Error::other("another program is using it. Close the program and try again"));
        }
        thread::sleep(Duration::from_millis(250));
    }
    control(&file, FSCTL_DISMOUNT_VOLUME, &[], &mut [])?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        io::{Read, Seek, SeekFrom},
        process::Command,
    };

    use super::*;
    use crate::disk::copy::tests::packed;

    #[test]
    fn no_disk_of_this_computer_is_offered() {
        let system = PathBuf::from(std::env::var_os("SystemDrive").unwrap());
        assert!(disks().iter().all(|disk| !disk.places.iter().any(|place| place.starts_with(&system))));
        let volumes = volumes();
        let all: Vec<Disk> = (0..MOST).filter_map(|number| look(number, &volumes)).map(|found| found.disk).collect();
        let with_windows = all.iter().find(|disk| disk.places.iter().any(|place| place.starts_with(&system)));
        assert!(with_windows.is_some_and(|disk| disk.size > 10_000_000_000), "{all:?}");
    }

    /// A disk that is only a file.
    struct Pretend(PathBuf);

    impl Pretend {
        fn diskpart(&self, commands: &str) {
            let script = self.0.with_extension("txt");
            fs::write(&script, format!("select vdisk file=\"{}\"\n{commands}", self.0.display())).unwrap();
            let said = Command::new("diskpart").arg("/s").arg(&script).output().unwrap();
            println!("{}", String::from_utf8_lossy(&said.stdout));
            assert!(said.status.success());
        }
    }

    impl Drop for Pretend {
        fn drop(&mut self) {
            self.diskpart("detach vdisk\n");
        }
    }

    /// Only an administrator can connect such a disk, so this is for the computers that run all tests.
    #[test]
    fn a_disk_in_use_is_replaced() {
        if std::env::var_os("CI").is_none() {
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        let (image, bytes) = packed(folder.path());
        let file = folder.path().join("disk.vhdx");
        let script = folder.path().join("make.txt");
        fs::write(&script, format!("create vdisk file=\"{}\" maximum=100\n", file.display())).unwrap();
        assert!(Command::new("diskpart").arg("/s").arg(&script).output().unwrap().status.success());
        let pretend = Pretend(file);
        pretend.diskpart("attach vdisk\ncreate partition primary\nformat fs=fat32 label=OLD quick\nassign\n");
        let volumes = volumes();
        let found = (0..MOST).filter_map(|number| look(number, &volumes)).map(|found| found.disk);
        let disk = found.filter(|disk| disk.size == 100 << 20).last().expect("there is no such disk");
        let place = disk.places.first().expect("it shows no files").clone();
        fs::write(place.join("old.txt"), "old").unwrap();
        // Nobody can write onto it as long as somebody uses it.
        let used = File::open(place.join("old.txt")).unwrap();
        assert!(replace(&image, &disk, |_| Ok(())).is_err());
        drop(used);
        let mut heard = Vec::new();
        replace(&image, &disk, |says| {
            heard.push(says);
            Ok(())
        })
        .unwrap();
        assert!(!place.join("old.txt").exists());
        let mut disk = BufReader::with_capacity(1 << 20, open(&path(disk.number), 0x8000_0000).unwrap());
        disk.seek(SeekFrom::Start(0)).unwrap();
        let mut there = vec![0; bytes.len().next_multiple_of(4096)];
        disk.read_exact(&mut there).unwrap();
        assert!(there[..bytes.len()] == bytes[..]);
        assert!(heard.len() > 5);
    }
}
