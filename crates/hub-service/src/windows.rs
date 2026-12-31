use std::{
    ffi::{OsStr, OsString},
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, bail, ensure};
use hub_keeper::{KEEPER, SERVER, SMART_HOME, file_name};
use windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_CANCELLED, ERROR_SERVICE_DOES_NOT_EXIST, HANDLE, HLOCAL, LocalFree},
        NetworkManagement::WindowsFirewall::{INetFwPolicy2, NET_FW_PROFILE2_PUBLIC, NetFwPolicy2},
        Security::{
            ACL,
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW,
                SDDL_REVISION_1, SE_FILE_OBJECT, SetNamedSecurityInfoW,
            },
            DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, GetSecurityDescriptorOwner, GetTokenInformation,
            LookupAccountNameW, OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
            PSID, SID_NAME_USE, SetTokenInformation, TOKEN_ADJUST_DEFAULT, TOKEN_OWNER, TOKEN_QUERY, TOKEN_USER,
            TokenOwner, TokenUser,
        },
        System::{
            Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree},
            Services::{
                ChangeServiceConfigW, ENUM_SERVICE_TYPE, SC_HANDLE, SERVICE_AUTO_START, SERVICE_DEMAND_START,
                SERVICE_ERROR, SERVICE_NO_CHANGE, SetServiceObjectSecurity,
            },
            Threading::{GetCurrentProcess, GetExitCodeProcess, INFINITE, OpenProcessToken, WaitForSingleObject},
        },
        UI::{
            Shell::{
                FOLDERID_ProgramData, FOLDERID_ProgramFiles, IsUserAnAdmin, KF_FLAG_DEFAULT, SEE_MASK_NOASYNC,
                SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, SHGetKnownFolderPath, ShellExecuteExW,
            },
            WindowsAndMessaging::SW_HIDE,
        },
    },
    core::{BSTR, GUID, HSTRING, Owned, PCWSTR, PWSTR, w},
};
use windows_registry::LOCAL_MACHINE;
use windows_service::{
    Error,
    service::{
        Service, ServiceAccess, ServiceAction, ServiceActionType, ServiceErrorControl, ServiceFailureActions,
        ServiceFailureResetPeriod, ServiceInfo, ServiceStartType, ServiceState, ServiceType,
    },
    service_manager::{ServiceManager, ServiceManagerAccess},
};

use crate::{ABOUT, State, TITLE};

pub const IS_POSSIBLE: bool = true;

/// What Windows calls the service. It is also the name of its account, which Windows makes by itself.
const NAME: &str = "PrivateHomeHub";
/// Where Windows lists what is installed, for everybody.
const ENTRY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\PrivateHomeHubServer";
const FOR_VISITORS: &str = "Private Home Hub (web address)";
/// Of the firewall, each for one program.
const RULES: [(&str, &str, &[&str]); 5] = [
    ("Private Home Hub", SERVER, &["profile=private,domain"]),
    // Windows takes many networks at home for public ones until somebody says otherwise.
    ("Private Home Hub (local network)", SERVER, &["profile=public", "remoteip=localsubnet"]),
    // Visitors that the router sends here come from anywhere. The hub only listens there while somebody has a use for it.
    (FOR_VISITORS, SERVER, &["profile=public", "protocol=TCP", "localport=7447"]),
    // Devices say by themselves where they are and what changed, also those that are new here. They are all at home.
    // Those in a Thread network of another device have addresses of their own.
    ("Private Home Hub (smart home)", SMART_HOME, &["profile=private,domain"]),
    ("Private Home Hub (smart home, local network)", SMART_HOME, &["profile=public", "remoteip=localsubnet,fc00::/7"]),
];
const _: () = assert!(hub_protocol::WEB_PORT == 7447);

/// The numbers of these accounts are the same on every Windows, unlike their names.
const ADMINISTRATORS: &str = "S-1-5-32-544";
const SYSTEM: &str = "S-1-5-18";

/// How long the hub gets to finish what it is doing, also when the computer shuts down.
const PATIENCE: Duration = Duration::from_secs(90);

pub fn programs_folder() -> io::Result<PathBuf> {
    Ok(known_folder(&FOLDERID_ProgramFiles)?.join(TITLE))
}

/// What the hub has to itself, also for what is next to its data.
fn own_folder() -> io::Result<PathBuf> {
    Ok(known_folder(&FOLDERID_ProgramData)?.join(NAME))
}

pub fn usual_data_folder() -> io::Result<PathBuf> {
    Ok(own_folder()?.join("data"))
}

/// Not from the environment, which other programs can change.
fn known_folder(folder: &GUID) -> io::Result<PathBuf> {
    // SAFETY: Windows returns a text that ends with a zero, and it belongs to us until we give it back.
    #[allow(unsafe_code)]
    unsafe {
        let path = SHGetKnownFolderPath(folder, KF_FLAG_DEFAULT, None)?;
        let copy = path.to_hstring();
        CoTaskMemFree(Some(path.as_ptr().cast()));
        Ok(copy.to_os_string().into())
    }
}

pub fn is_administrator() -> bool {
    // SAFETY: only asks who this program runs as.
    #[allow(unsafe_code)]
    unsafe {
        IsUserAnAdmin().as_bool()
    }
}

/// From now on, what this program creates belongs to the account that it runs in. If an administrator started it, Windows
/// would otherwise give it to all administrators together. So whoever does the work of the installed hub must not do this:
/// a person would then own a part of what only the hub may read.
pub fn own_what_it_creates() -> io::Result<()> {
    // Who it is, and after that their number, which has up to 68 bytes. Windows wants it to be aligned.
    let mut who = [0u64; 12];
    let mut token = HANDLE::default();
    // SAFETY: Windows writes no more into `who` than its size, and the number is in there until the end of this function.
    #[allow(unsafe_code)]
    unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY | TOKEN_ADJUST_DEFAULT, &mut token)?;
        let token = Owned::new(token);
        let room = size_of_val(&who) as u32;
        GetTokenInformation(*token, TokenUser, Some(who.as_mut_ptr().cast()), room, &mut 0)?;
        let owner = TOKEN_OWNER { Owner: (*who.as_ptr().cast::<TOKEN_USER>()).User.Sid };
        SetTokenInformation(*token, TokenOwner, (&raw const owner).cast(), size_of_val(&owner) as u32)?;
    }
    Ok(())
}

/// Everybody may ask this.
pub fn state() -> Option<State> {
    let service = open(ServiceAccess::QUERY_STATUS).ok().flatten()?;
    Some(match service.query_status().ok()?.current_state {
        ServiceState::Stopped => State::Stopped,
        _ => State::Runs,
    })
}

pub fn starts_automatically() -> Option<bool> {
    let service = open(ServiceAccess::QUERY_CONFIG).ok().flatten()?;
    Some(service.query_config().ok()?.start_type == ServiceStartType::AutoStart)
}

/// `None` if there is no such service.
fn open(access: ServiceAccess) -> anyhow::Result<Option<Service>> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    match manager.open_service(NAME, access) {
        Ok(service) => Ok(Some(service)),
        Err(Error::Winapi(error)) if error.raw_os_error() == Some(ERROR_SERVICE_DOES_NOT_EXIST.0 as i32) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// Tells the system about the hub, or about what has changed. Without `arguments` it starts as before, and without
/// `automatic` it goes on starting with the computer or not. A new hub does.
pub fn enter(arguments: Option<&[String]>, automatic: Option<bool>) -> anyhow::Result<()> {
    let service = match open(ServiceAccess::ALL_ACCESS)? {
        Some(service) => {
            if let Some(arguments) = arguments {
                service.change_config(&about(arguments, service.query_config()?.start_type)?)?;
            }
            service
        }
        None => {
            let access = ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE;
            let manager = ServiceManager::local_computer(None::<&str>, access)?;
            let start = if automatic == Some(false) { ServiceStartType::OnDemand } else { ServiceStartType::AutoStart };
            manager.create_service(&about(arguments.unwrap_or_default(), start)?, ServiceAccess::ALL_ACCESS)?
        }
    };
    service.set_description(ABOUT)?;
    // The keeper ends with an error when a newer one is to take its place.
    let again = |delay| ServiceAction { action_type: ServiceActionType::Restart, delay: Duration::from_secs(delay) };
    service.update_failure_actions(ServiceFailureActions {
        reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(24 * 60 * 60)),
        reboot_msg: None,
        command: None,
        actions: Some(vec![again(1), again(10), again(60)]),
    })?;
    service.set_failure_actions_on_non_crash_failures(true)?;
    service.set_preshutdown_timeout(PATIENCE)?;
    // As Windows makes it, except that whoever uses this computer may also start it (RP). Only administrators stop it.
    let rights = "D:(A;;CCLCSWRPWPDTLOCRRC;;;SY)(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;BA)(A;;CCLCSWRPLOCRRC;;;IU)\
                  (A;;CCLCSWLOCRRC;;;SU)";
    let rights = Rights::read(rights)?;
    // SAFETY: both are valid until after the call.
    #[allow(unsafe_code)]
    unsafe {
        SetServiceObjectSecurity(SC_HANDLE(service.raw_handle()), DACL_SECURITY_INFORMATION, rights.0)?;
    }
    drop(service);
    if let Some(automatic) = automatic {
        set_automatic(automatic)?;
    }
    let_in()?;
    enter_list()
}

fn about(arguments: &[String], start_type: ServiceStartType) -> io::Result<ServiceInfo> {
    let arguments = [hub_keeper::SERVICE].into_iter().chain(arguments.iter().map(String::as_str));
    Ok(ServiceInfo {
        name: NAME.into(),
        display_name: TITLE.into(),
        service_type: ServiceType::OWN_PROCESS,
        start_type,
        error_control: ServiceErrorControl::Normal,
        executable_path: programs_folder()?.join(file_name(KEEPER)),
        launch_arguments: arguments.map(OsString::from).collect(),
        dependencies: vec![],
        account_name: Some(account().into()),
        // Windows takes care of that.
        account_password: None,
    })
}

fn account() -> String {
    format!(r"NT SERVICE\{NAME}")
}

/// Whether the firewall ends connections from the internet, although the router at home sends them here. Windows does that
/// on a network that it takes for a public one, and a hub that was installed long ago misses the rule against it.
pub fn keeps_visitors_out() -> bool {
    // On a thread of its own, because Windows wants to know from each what it is used for.
    let looked = thread::spawn(|| -> windows::core::Result<bool> {
        // SAFETY: nothing here outlives this thread.
        #[allow(unsafe_code)]
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let firewall: INetFwPolicy2 = CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER)?;
            let is_public = firewall.CurrentProfileTypes()? & NET_FW_PROFILE2_PUBLIC.0 != 0;
            let is_on = firewall.get_FirewallEnabled(NET_FW_PROFILE2_PUBLIC)?.as_bool();
            let rules = firewall.Rules()?;
            Ok(is_public && is_on && rules.Item(&BSTR::from(FOR_VISITORS)).is_err())
        }
    });
    match looked.join() {
        Ok(Ok(keeps_out)) => keeps_out,
        Ok(Err(error)) => {
            tracing::warn!(%error, "Windows doesn't say what its firewall does");
            false
        }
        Err(_) => false,
    }
}

/// A service can't ask whether other devices may connect to it, the way programs do that somebody starts.
pub fn let_in() -> anyhow::Result<()> {
    let programs = programs_folder()?;
    for (name, program, limits) in RULES {
        let name = format!("name={name}");
        let _ = netsh(&["delete", "rule", &name]);
        let program = format!("program={}", programs.join(file_name(program)).display());
        let rule = ["add", "rule", &name, "dir=in", "action=allow", &program, "enable=yes"];
        netsh(&[&rule, limits].concat()).context("Couldn't allow connections in Windows Firewall")?;
    }
    Ok(())
}

fn netsh(what: &[&str]) -> anyhow::Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = Command::new("netsh");
    command.args(["advfirewall", "firewall"]).args(what).stdin(Stdio::null()).creation_flags(CREATE_NO_WINDOW);
    let done = command.output()?;
    ensure!(done.status.success(), "{}", String::from_utf8_lossy(&done.stdout).trim());
    Ok(())
}

/// Puts the hub into the list of installed apps, where people look for what they want to remove.
fn enter_list() -> anyhow::Result<()> {
    let (programs, entry) = (programs_folder()?, LOCAL_MACHINE.create(ENTRY)?);
    let server = programs.join(file_name(SERVER));
    for (name, value) in [
        ("DisplayName", format!("{TITLE} (hub)")),
        ("DisplayIcon", server.display().to_string()),
        ("Publisher", TITLE.to_owned()),
        ("InstallLocation", programs.display().to_string()),
        ("UninstallString", format!("\"{}\" uninstall", server.display())),
    ] {
        entry.set_string(name, value)?;
    }
    for name in ["NoModify", "NoRepair"] {
        entry.set_u32(name, 1)?;
    }
    Ok(())
}

/// The hub may replace its programs, but not say who else may. Everybody may read and start them.
pub fn give_programs(folder: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(folder).with_context(|| format!("Couldn't create {}", folder.display()))?;
    let hub = sid(&account())?;
    give(folder, &format!("O:BAD:(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1301bf;;;{hub})(A;OICI;0x1200a9;;;BU)"))
}

/// Nobody but the hub gets to its data, apart from the system and administrators, whom nothing can keep out.
pub fn give_data(folder: &Path) -> anyhow::Result<()> {
    let own = own_folder()?;
    close(if folder.starts_with(&own) { &own } else { folder })?;
    Ok(fs::create_dir_all(folder)?)
}

fn close(folder: &Path) -> anyhow::Result<()> {
    let hub = sid(&account())?;
    // Everybody may make folders in some places. Whoever did would stay the owner of what they put in there.
    if folder.exists() {
        let owner = owner(folder)?;
        ensure!(
            [&*hub, ADMINISTRATORS, SYSTEM].contains(&&*owner) || fs::read_dir(folder)?.next().is_none(),
            "{} belongs to another user of this computer. Rename it and try again",
            folder.display()
        );
    }
    fs::create_dir_all(folder).with_context(|| format!("Couldn't create {}", folder.display()))?;
    give(folder, &format!("O:BAD:(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;{hub})"))
}

/// Changes who may do what with a folder and everything in it. Nothing of what counts for the folder around it counts in
/// here.
fn give(folder: &Path, rights: &str) -> anyhow::Result<()> {
    let rights = Rights::read(rights)?;
    let what = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION;
    let (mut owner, mut list) = (PSID::default(), std::ptr::null_mut::<ACL>());
    // SAFETY: `owner` and `list` point into `rights`, which lives until the end of this function.
    #[allow(unsafe_code)]
    unsafe {
        GetSecurityDescriptorOwner(rights.0, &mut owner, &mut Default::default())?;
        GetSecurityDescriptorDacl(rights.0, &mut Default::default(), &mut list, &mut Default::default())?;
        SetNamedSecurityInfoW(&HSTRING::from(folder), SE_FILE_OBJECT, what, Some(owner), None, Some(list), None).ok()
    }
    .with_context(|| format!("Couldn't protect {}", folder.display()))
}

/// Who may do what, in the way that Windows wants it.
struct Rights(PSECURITY_DESCRIPTOR);

impl Rights {
    fn read(text: &str) -> io::Result<Self> {
        let mut rights = PSECURITY_DESCRIPTOR::default();
        // SAFETY: Windows only reads the text, and fills `rights`.
        #[allow(unsafe_code)]
        unsafe {
            let text = HSTRING::from(text);
            ConvertStringSecurityDescriptorToSecurityDescriptorW(&text, SDDL_REVISION_1, &mut rights, None)?;
        }
        Ok(Self(rights))
    }
}

impl Drop for Rights {
    fn drop(&mut self) {
        // SAFETY: Windows made it for us, and nobody has it after this.
        #[allow(unsafe_code)]
        unsafe {
            LocalFree(Some(HLOCAL(self.0.0)));
        }
    }
}

fn owner(folder: &Path) -> anyhow::Result<String> {
    let (mut owner, mut all) = (PSID::default(), PSECURITY_DESCRIPTOR::default());
    let path = HSTRING::from(folder);
    // SAFETY: `owner` points into `all`, which goes away after the last time that it is read.
    #[allow(unsafe_code)]
    unsafe {
        GetNamedSecurityInfoW(
            &path,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            None,
            None,
            &mut all,
        )
        .ok()?;
        let _all = Rights(all);
        Ok(written(owner)?)
    }
}

/// The number that Windows knows an account by, such as `S-1-5-80-…`.
fn sid(account: &str) -> io::Result<String> {
    let (mut number, mut domain) = ([0u8; 68], [0u16; 256]);
    let (mut long, mut domain_long) = (number.len() as u32, domain.len() as u32);
    let owner = PSID(number.as_mut_ptr().cast());
    // SAFETY: Windows writes no more into both than their lengths say.
    #[allow(unsafe_code)]
    unsafe {
        LookupAccountNameW(
            PCWSTR::null(),
            &HSTRING::from(account),
            Some(owner),
            &mut long,
            Some(PWSTR(domain.as_mut_ptr())),
            &mut domain_long,
            &mut SID_NAME_USE::default(),
        )?;
        written(owner)
    }
}

/// # Safety
/// It has to be one that Windows made and that is still there.
#[allow(unsafe_code)]
unsafe fn written(sid: PSID) -> io::Result<String> {
    let mut text = PWSTR::null();
    // SAFETY: Windows returns a text that ends with a zero, and it belongs to us until we give it back.
    unsafe {
        ConvertSidToStringSidW(sid, &mut text)?;
        let copy = text.to_string().map_err(io::Error::other);
        LocalFree(Some(HLOCAL(text.as_ptr().cast())));
        copy
    }
}

pub fn set_automatic(on: bool) -> anyhow::Result<()> {
    let service = open(ServiceAccess::CHANGE_CONFIG)?.context("The hub isn't installed")?;
    let start = if on { SERVICE_AUTO_START } else { SERVICE_DEMAND_START };
    let same = PCWSTR::null();
    // SAFETY: the service is open until the end of this function. Everything but the start stays as it is.
    #[allow(unsafe_code)]
    unsafe {
        ChangeServiceConfigW(
            SC_HANDLE(service.raw_handle()),
            ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE),
            start,
            SERVICE_ERROR(SERVICE_NO_CHANGE),
            same,
            same,
            None,
            same,
            same,
            same,
            same,
        )?;
    }
    Ok(())
}

/// Starts it, unless it runs already. Everybody may do that.
pub fn start() -> anyhow::Result<()> {
    let access = ServiceAccess::QUERY_STATUS | ServiceAccess::START;
    let service = open(access)?.context("The hub isn't installed")?;
    // One that is just stopping has to be gone first.
    let status = settle(&service, ServiceState::StopPending)?;
    if status == ServiceState::Stopped {
        service.start::<&OsStr>(&[]).context("Windows couldn't start the hub")?;
    }
    Ok(())
}

/// Stops it and waits until it has. False if it did not run.
pub fn stop() -> anyhow::Result<bool> {
    let Some(service) = open(ServiceAccess::QUERY_STATUS | ServiceAccess::STOP)? else { return Ok(false) };
    let ran = match service.query_status()?.current_state {
        ServiceState::Stopped => false,
        ServiceState::StopPending => true,
        _ => service.stop().map(|_| true).context("Windows couldn't stop the hub")?,
    };
    match settle(&service, ServiceState::StopPending)? {
        ServiceState::Stopped => Ok(ran),
        _ => bail!("The hub doesn't stop"),
    }
}

/// Waits while the service is in a state that does not last.
fn settle(service: &Service, passing: ServiceState) -> anyhow::Result<ServiceState> {
    let since = Instant::now();
    loop {
        let now = service.query_status()?.current_state;
        if now != passing || since.elapsed() > PATIENCE {
            return Ok(now);
        }
        thread::sleep(Duration::from_millis(100));
    }
}

/// Removes the programs and everything the system knows about them. The data stays.
pub fn take_away() -> anyhow::Result<()> {
    stop()?;
    if let Some(service) = open(ServiceAccess::DELETE)? {
        service.delete()?;
    }
    for (name, ..) in RULES {
        let _ = netsh(&["delete", "rule", &format!("name={name}")]);
    }
    let _ = LOCAL_MACHINE.remove_tree(ENTRY);
    let (programs, this) = (programs_folder()?, std::env::current_exe()?);
    let Ok(files) = fs::read_dir(&programs) else { return Ok(()) };
    for file in files.flatten().map(|file| file.path()).filter(|file| *file != this) {
        hub_keeper::remove(&file)?;
    }
    if this.starts_with(&programs) {
        // Windows keeps a program that runs. So this one goes as soon as it has ended.
        self_replace::self_delete_outside_path(&programs)?;
    }
    // Only if nothing is in it any more.
    let _ = fs::remove_dir(programs);
    Ok(())
}

/// The error of [`start_as_administrator`] if somebody has answered the question of Windows with no.
pub const WAS_REFUSED: i32 = ERROR_CANCELLED.0 as i32;

/// A program that runs with the rights of an administrator.
pub struct Elevated(HANDLE);

// SAFETY: a handle of a program can be used from everywhere.
#[allow(unsafe_code)]
unsafe impl Send for Elevated {}

/// Starts a program with the rights of an administrator, without a window. Windows asks whoever sits at the computer, and
/// this waits for the answer. No argument may have a quotation mark in it.
pub fn start_as_administrator(program: &Path, arguments: &[&str]) -> io::Result<Elevated> {
    let line: Vec<String> = arguments.iter().map(|word| format!("\"{word}\"")).collect();
    let (program, line) = (HSTRING::from(program), HSTRING::from(line.join(" ")));
    let mut about = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(program.as_ptr()),
        lpParameters: PCWSTR(line.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: all texts live until after the call. The handle that Windows fills in belongs to us.
    #[allow(unsafe_code)]
    unsafe {
        ShellExecuteExW(&mut about).map_err(|_| io::Error::last_os_error())?;
    }
    Ok(Elevated(about.hProcess))
}

impl Elevated {
    /// Waits until it has ended, and says whether everything went well.
    pub fn wait(&self) -> io::Result<bool> {
        let mut code = 0;
        // SAFETY: the handle is open for as long as this is there.
        #[allow(unsafe_code)]
        unsafe {
            WaitForSingleObject(self.0, INFINITE);
            GetExitCodeProcess(self.0, &mut code)?;
        }
        Ok(code == 0)
    }
}

impl Drop for Elevated {
    fn drop(&mut self) {
        // SAFETY: nobody else has it.
        #[allow(unsafe_code)]
        let _ = unsafe { CloseHandle(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_an_administrator_creates_belongs_to_them_alone() {
        own_what_it_creates().unwrap();
        let folder = std::env::temp_dir().join(format!("homehub-owner-{}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let (found, me) = (owner(&folder), sid(&std::env::var("USERNAME").unwrap()));
        fs::remove_dir(&folder).unwrap();
        assert_eq!(found.unwrap(), me.unwrap());
    }
}
