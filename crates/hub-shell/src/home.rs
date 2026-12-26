//! The home that commands in a sandbox have instead of the person's. Every folder has its own, so that one project can't
//! leave anything there that runs in another one. What is downloaded is kept for all of them.

use std::{
    ffi::{OsStr, OsString},
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use crate::{git, person::Person};

/// What tools keep of their downloads, by the variable that tells them where.
const DOWNLOADS: &[(&str, &str)] = &[
    ("BUN_INSTALL_CACHE_DIR", "bun"),
    ("CARGO_HOME", "cargo"),
    ("CCACHE_DIR", "ccache"),
    ("COMPOSER_CACHE_DIR", "composer"),
    ("CYPRESS_CACHE_FOLDER", "cypress"),
    ("DENO_DIR", "deno"),
    ("GOCACHE", "go-build"),
    ("GOPATH", "go"),
    ("HF_HOME", "huggingface"),
    ("NUGET_PACKAGES", "nuget"),
    ("PIP_CACHE_DIR", "pip"),
    ("PLAYWRIGHT_BROWSERS_PATH", "playwright"),
    ("POETRY_CACHE_DIR", "poetry"),
    ("PUB_CACHE", "pub"),
    ("PUPPETEER_CACHE_DIR", "puppeteer"),
    ("UV_CACHE_DIR", "uv"),
    ("UV_PYTHON_INSTALL_DIR", "uv-python"),
    ("YARN_CACHE_FOLDER", "yarn"),
    ("YARN_GLOBAL_FOLDER", "yarn-global"),
    ("ZIG_GLOBAL_CACHE_DIR", "zig"),
    ("electron_config_cache", "electron"),
    ("npm_config_cache", "npm"),
    ("pnpm_config_store_dir", "pnpm"),
];
/// Settings among the downloads that name programs to run, so no project may change them.
const SETTINGS_AMONG_THEM: [&str; 2] = ["cargo/config.toml", "cargo/credentials.toml"];

/// Parts of the names of variables that hold keys.
const SECRET: [&str; 11] =
    ["TOKEN", "SECRET", "PASSWORD", "PASSWD", "PASSPHRASE", "CREDENTIAL", "APIKEY", "_KEY", "KEY_", "_PAT", "_AUTH"];
/// They lead to the person's own keys, settings and running programs.
const THEIRS: [&str; 16] = [
    "AWS_PROFILE",
    "BASH_ENV",
    "DBUS_SESSION_BUS_ADDRESS",
    "DOCKER_HOST",
    "ENV",
    "GIT_ASKPASS",
    "GIT_CONFIG_GLOBAL",
    "GIT_SSH",
    "GIT_SSH_COMMAND",
    "GNUPGHOME",
    "HOMEDRIVE",
    "HOMEPATH",
    "KUBECONFIG",
    "RUSTC_WRAPPER",
    "SSH_AGENT_PID",
    "SSH_ASKPASS",
];
const MOST_UNUSED: Duration = Duration::from_secs(60 * 24 * 60 * 60);

pub struct Home {
    pub place: PathBuf,
    pub downloads: PathBuf,
}

impl Home {
    /// Makes the home for a folder, among all that lie in `own`.
    pub fn of(folder: &Path, own: &Path) -> io::Result<Self> {
        let name = blake3::hash(folder.as_os_str().as_encoded_bytes()).to_hex();
        let home = Self { place: own.join("homes").join(&name[..16]), downloads: own.join("downloads") };
        for inside in ["AppData/Local", "AppData/Roaming/npm", ".config/git", ".local/bin"] {
            fs::create_dir_all(home.place.join(inside))?;
        }
        make_private(&home.temp())?;
        if cfg!(windows) {
            // Windows looks for certificates that aren't valid any more, but not through the proxy. curl is content without.
            fs::write(home.place.join(".curlrc"), "ssl-revoke-best-effort\n")?;
        }
        for (_, name) in DOWNLOADS {
            fs::create_dir_all(home.downloads.join(name))?;
        }
        for file in home.settings_among_downloads() {
            if !file.exists() {
                fs::write(file, "")?;
            }
        }
        // Says when it was used the last time.
        fs::write(home.place.join("folder.txt"), folder.as_os_str().as_encoded_bytes())?;
        Ok(home)
    }

    /// What no project may change.
    pub fn settings_among_downloads(&self) -> impl Iterator<Item = PathBuf> {
        SETTINGS_AMONG_THEM.iter().map(|file| self.downloads.join(file))
    }

    /// Sets git up the way the person has it.
    pub fn set_up_git(&self, folder: &Path, person: &Person) -> io::Result<()> {
        if let Some(settings) = git::settings(folder) {
            fs::write(self.place.join(".gitconfig"), settings)?;
        }
        if let Some(left_out) = git::left_out(person) {
            fs::write(self.place.join(".config/git/ignore"), left_out)?;
        }
        Ok(())
    }

    pub fn temp(&self) -> PathBuf {
        // Programs talk to each other through sockets in there, and macOS only allows 103 letters for the path of one.
        match self.place.file_name().filter(|_| cfg!(target_os = "macos")) {
            Some(name) => std::env::temp_dir().join(name),
            None => self.place.join("Temp"),
        }
    }

    /// What programs find in their environment. They get to the internet through the port.
    pub fn variables(&self, person: &Person, port: u16) -> Vec<(OsString, OsString)> {
        let mut all =
            Variables(person.variables.iter().filter(|(name, value)| is_harmless(name, value)).cloned().collect());
        let inside = |name: &str| OsString::from(self.place.join(name));
        for name in ["HOME", "USERPROFILE", "DOTNET_CLI_HOME"] {
            all.set(name, self.place.clone());
        }
        for name in ["TEMP", "TMP", "TMPDIR"] {
            all.set(name, self.temp());
        }
        all.set("APPDATA", inside("AppData/Roaming"));
        all.set("LOCALAPPDATA", inside("AppData/Local"));
        for name in ["XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_RUNTIME_DIR"] {
            all.0.retain(|(other, _)| other != name);
        }
        if cfg!(target_os = "macos") {
            // For what would otherwise lie in `/tmp`, which everybody shares.
            all.set("XDG_RUNTIME_DIR", self.temp());
            // Otherwise .NET writes every address like one of IPv6, and then Seatbelt doesn't recognise this computer.
            all.set("DOTNET_SYSTEM_NET_DISABLEIPV6", "1");
        }
        if cfg!(windows) {
            // For the same reason as in `.curlrc`.
            all.set("CARGO_HTTP_CHECK_REVOKE", "false");
        }
        // Nothing stays when a command is over.
        all.set("DOTNET_CLI_USE_MSBUILD_SERVER", "0");
        all.set("MSBUILDDISABLENODEREUSE", "1");
        for (name, folder) in DOWNLOADS {
            all.set(name, self.downloads.join(folder));
        }
        // What somebody installs for all of their own commands is only there for this folder.
        all.set("CARGO_INSTALL_ROOT", inside(".cargo"));
        all.set("GOBIN", inside("go/bin"));
        all.set("GRADLE_USER_HOME", inside(".gradle"));
        all.set("npm_config_prefix", inside("AppData/Roaming/npm"));
        all.set("RUSTUP_HOME", person.folder("RUSTUP_HOME").unwrap_or_else(|| person.home.join(".rustup")));
        // A package in there could not be deleted otherwise.
        all.set("GOFLAGS", "-modcacherw");
        all.set("GIT_CONFIG_NOSYSTEM", if self.place.join(".gitconfig").exists() { "1" } else { "0" });
        all.set("PATH", self.path(person));

        let proxy = format!("http://127.0.0.1:{port}");
        for name in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
            all.set(name, &proxy);
            // Some programs only know one of the two ways to write it.
            #[cfg(unix)]
            all.set(&name.to_lowercase(), &proxy);
        }
        all.set("NO_PROXY", "localhost,127.0.0.1,::1");
        all.set("NODE_USE_ENV_PROXY", "1");
        let java = ["http", "https"].map(|kind| format!("-D{kind}.proxyHost=127.0.0.1 -D{kind}.proxyPort={port}"));
        // For the same reason as with .NET.
        let only_v4 = if cfg!(target_os = "macos") { " -Djava.net.preferIPv4Stack=true" } else { "" };
        let java = format!("\"-Duser.home={}\" {}{only_v4}", self.place.display(), java.join(" "));
        all.set("JAVA_TOOL_OPTIONS", java);
        // Maven doesn't look at those unless it is told to, by one name up to version 3 and by another after that.
        let theirs = all.get("MAVEN_OPTS");
        let maven = ["connector.http", "transport.apache"].map(|it| format!(" -Daether.{it}.useSystemProperties=true"));
        all.set("MAVEN_OPTS", theirs + &maven.concat());
        all.0
    }

    fn path(&self, person: &Person) -> OsString {
        let own = [".local/bin", ".cargo/bin", "go/bin", "AppData/Roaming/npm", "AppData/Roaming/npm/bin"];
        let own = own.into_iter().map(|folder| self.place.join(folder));
        let is_useful = |folder: &PathBuf| !person.is_personal(folder) && !is_the_store(folder);
        let theirs = person.path().into_iter().filter(is_useful);
        // The shims for Python among the apps from the store don't work in here, so it is found where it really is.
        let python = person.folder("LOCALAPPDATA").map(|place| place.join("Python")).into_iter().flat_map(|place| {
            let mut found: Vec<_> =
                fs::read_dir(place).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
            found.retain(|folder| folder.join("python.exe").is_file());
            found.sort_by_key(|folder| std::cmp::Reverse(folder.metadata().and_then(|about| about.modified()).ok()));
            found.into_iter().flat_map(|folder| [folder.join("Scripts"), folder])
        });
        std::env::join_paths(own.chain(theirs).chain(python)).unwrap_or_default()
    }
}

/// A folder that nobody else on this computer can look into.
fn make_private(folder: &Path) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    #[cfg(unix)]
    fs::set_permissions(folder, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

struct Variables(Vec<(OsString, OsString)>);

impl Variables {
    fn get(&self, name: &str) -> String {
        let found = self.0.iter().find(|(other, _)| other == name);
        found.map(|(_, value)| value.to_string_lossy().into_owned()).unwrap_or_default()
    }

    fn set(&mut self, name: &str, value: impl AsRef<OsStr>) {
        self.0.retain(|(other, _)| if cfg!(windows) { !other.eq_ignore_ascii_case(name) } else { other != name });
        self.0.push((name.into(), value.as_ref().into()));
    }
}

fn is_the_store(folder: &Path) -> bool {
    folder.file_name().is_some_and(|name| name == "WindowsApps")
}

fn is_harmless(name: &OsStr, value: &OsStr) -> bool {
    let (name, value) = (name.to_string_lossy().to_uppercase(), value.to_string_lossy());
    // Such as `postgres://kim:secret@localhost`.
    let names_somebody = value.split_once("://").is_some_and(|(_, rest)| {
        rest.split(['/', '?'])
            .next()
            .is_some_and(|host| host.rsplit_once('@').is_some_and(|(who, _)| who.contains(':')))
    });
    !names_somebody && !THEIRS.contains(&name.as_str()) && !SECRET.iter().any(|part| name.contains(part))
}

/// Forgets the homes of folders in which nothing has run for long.
pub fn tidy(own: &Path) {
    let old = |home: &PathBuf| {
        let used = home.join("folder.txt").metadata().and_then(|about| about.modified());
        used.is_ok_and(|used| SystemTime::now().duration_since(used).is_ok_and(|unused| unused > MOST_UNUSED))
    };
    let homes = fs::read_dir(own.join("homes")).into_iter().flatten().flatten().map(|entry| entry.path());
    for home in homes.filter(old) {
        if let Err(error) = fs::remove_dir_all(&home) {
            tracing::debug!("An old home stays: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_stay_outside() {
        let harmless = |name: &str, value: &str| is_harmless(name.as_ref(), value.as_ref());
        assert!(harmless("PATH", "/usr/bin") && harmless("LANG", "en_US.UTF-8") && harmless("KEYBOARD", "us"));
        assert!(harmless("DATABASE_URL", "postgres://localhost/a@b") && harmless("PROXY", "http://proxy:80/"));
        for (name, value) in [
            ("GITHUB_TOKEN", "x"),
            ("aws_secret_access_key", "x"),
            ("OPENAI_API_KEY", "x"),
            ("DATABASE_URL", "postgres://kim:secret@localhost/a"),
            ("SSH_AUTH_SOCK", "/tmp/x"),
        ] {
            assert!(!harmless(name, value), "{name}");
        }
    }

    #[test]
    fn it_has_a_place_of_its_own_for_everything() {
        let place = tempfile::tempdir().unwrap();
        let home = Home::of(Path::new("/work/a"), place.path()).unwrap();
        let other = Home::of(Path::new("/work/b"), place.path()).unwrap();
        assert!(home.place != other.place && home.downloads == other.downloads);
        let programs = place.path().join("programs");
        let person = Person { home: "/home/kim".into(), variables: vec![("PATH".into(), programs.clone().into())] };
        let all = home.variables(&person, 4000);
        let get = |name: &str| all.iter().find(|(other, _)| other == name).map(|(_, value)| value.as_os_str()).unwrap();
        assert_eq!(get("HOME"), home.place);
        assert_eq!(get("CARGO_HOME"), home.downloads.join("cargo"));
        assert_eq!(get("RUSTUP_HOME"), Path::new("/home/kim/.rustup"));
        assert_eq!(std::env::split_paths(get("PATH")).last().unwrap(), programs);
        assert_eq!(get("HTTPS_PROXY"), "http://127.0.0.1:4000");
    }
}
