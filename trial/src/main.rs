//! Tries what works in a container of Windows: `trial <folder for it>`.
#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    windows::main();
}

#[cfg(windows)]
mod windows {
    use mxc_sdk::v1::{self, *};
    use mxc_sdk::v1::configs::*;
    use std::{collections::BTreeMap, env, fs, io::{Read, Write}, net::TcpListener, path::{Path, PathBuf}, thread, time::Instant};

    struct Trial {
        work: PathBuf,
        home: PathBuf,
        reads: Vec<String>,
        env: Vec<(String, String)>,
    }

    fn text(path: impl AsRef<Path>) -> String {
        path.as_ref().to_string_lossy().trim_start_matches(r"\\?\").to_owned()
    }

    impl Trial {
        fn request(&self, command: &str, network: bool) -> ContainerRequest {
            let git = self.work.join(".git");
            let mut reads = self.reads.clone();
            for kept in ["hooks", "config"] {
                if git.join(kept).exists() {
                    reads.push(text(git.join(kept)));
                }
            }
            let filesystem = FilesystemPolicy {
                readwrite_paths: vec![text(&self.work), text(&self.home)],
                readonly_paths: reads,
                ..Default::default()
            };
            let mut egress = NetworkEgressPolicy { default: Some(NetworkAction::Deny), ..Default::default() };
            let here = vec![NetworkPeerPolicy::new("127.0.0.0/8"), NetworkPeerPolicy::new("::1/128")];
            if network {
                egress.default = Some(NetworkAction::Allow);
            }
            egress.allow = Some(vec![NetworkRulePolicy { to: Some(here), ..Default::default() }]);
            let ingress = NetworkIngressPolicy { default: Some(NetworkAction::Deny), host_loopback: Some(NetworkAction::Allow) };
            let mut container = ProcessContainerConfig::default();
            container.capabilities = vec!["registryRead".into()];
            let mut ui = ProcessContainerUi::default();
            ui.isolation = ProcessContainerUiIsolation::Desktop;
            container.ui = Some(ui);
            ContainerRequest {
                working_directory: Some(text(&self.work)),
                environment: Some(self.env.clone()),
                filesystem: Some(filesystem),
                network: Some(NetworkPolicy { egress: Some(egress), ingress: Some(ingress), ..Default::default() }),
                ui: Some(UiPolicy { disable: false, ..Default::default() }),
                containment: Containment::ProcessContainer(container),
                ..ContainerRequest::new(command)
            }
        }

        fn run(&self, name: &str, command: &str) -> (i32, String) {
            self.run_with(name, command, true)
        }

        fn run_with(&self, name: &str, command: &str, network: bool) -> (i32, String) {
            let began = Instant::now();
            let mut options = SpawnExtendedOptions::default();
            options.stdio = SpawnStdio::MergedPipes;
            let result = v1::spawn_with_extended_options(self.request(command, network), options).map_err(|error| format!("{error:?}"));
            let (code, out) = match result {
                Err(error) => (-1, error),
                Ok(mut process) => {
                    let begun = began.elapsed().as_millis();
                    drop(process.take_stdin());
                    let mut out = process.take_stdout().unwrap();
                    let reading = thread::spawn(move || {
                        let mut all = Vec::new();
                        let _ = out.read_to_end(&mut all);
                        String::from_utf8_lossy(&all).into_owned()
                    });
                    let limit = Instant::now();
                    let code = loop {
                        match process.try_wait() {
                            Ok(Some(code)) => break code,
                            Ok(None) if limit.elapsed().as_secs() > 240 => {
                                let _ = process.kill();
                                break -2;
                            }
                            Ok(None) => thread::sleep(std::time::Duration::from_millis(15)),
                            Err(error) => { println!("wait: {error}"); break -3 }
                        }
                    };
                    let _ = process.wait();
                    (code, format!("(begun after {begun} ms)\n{}", reading.join().unwrap()))
                }
            };
            println!("\n=== {name}: exit {code} in {} ms", began.elapsed().as_millis());
            let lines: Vec<_> = out.lines().collect();
            for line in lines.iter().skip(lines.len().saturating_sub(25)) {
                println!("  {line}");
            }
            (code, out)
        }

        fn bash(&self, name: &str, script: &str) -> (i32, String) {
            let bash = env::var("TRIAL_BASH").unwrap_or(r"C:\Program Files\Git\bin\bash.exe".into());
            let file = self.home.join("script.sh");
            fs::write(&file, script).unwrap();
            self.run(name, &format!("\"{bash}\" \"{}\"", text(&file)))
        }
    }

    impl Trial {
        fn cmd(&self, name: &str, lines: &[&str]) -> (i32, String) {
            let file = self.home.join("script.cmd");
            let mut script = String::from("@echo off\r\n");
            for line in lines { script += &format!("echo ^> {}\r\n{line}\r\n", line.replace(['>', '<', '|', '&', '^', '%'], "_")); }
            fs::write(&file, script).unwrap();
            self.run(name, &format!("cmd.exe /d /c \"{}\"", text(&file)))
        }
        fn busybox(&self, name: &str, script: &str) -> (i32, String) {
            let file = self.home.join("script.sh");
            fs::write(&file, script).unwrap();
            self.run(name, &format!("\"{}\" sh \"{}\"", text(self.home.parent().unwrap().join("tools/busybox.exe")), text(&file)))
        }
    }

    /// Opens a place for named objects to programs in containers.
    fn open_directory(name: &str) -> i32 {
        use std::{ffi::c_void, ptr};
        #[repr(C)] struct UnicodeString { length: u16, maximum: u16, buffer: *const u16 }
        #[repr(C)] struct Attributes { length: u32, root: *mut c_void, name: *const UnicodeString, attributes: u32, security: *mut c_void, quality: *mut c_void }
        #[link(name = "ntdll")] unsafe extern "system" { fn NtCreateDirectoryObject(handle: *mut *mut c_void, access: u32, attributes: *const Attributes) -> i32; }
        #[link(name = "advapi32")] unsafe extern "system" { fn ConvertStringSecurityDescriptorToSecurityDescriptorW(text: *const u16, revision: u32, out: *mut *mut c_void, size: *mut u32) -> i32; }
        let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let sddl = wide("D:(A;OICI;GA;;;WD)(A;OICI;GA;;;AC)(A;OICI;GA;;;S-1-15-2-2)S:(ML;OICI;NW;;;LW)");
        let path = wide(name);
        unsafe {
            let mut security = ptr::null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), 1, &mut security, ptr::null_mut()) == 0 { return -1; }
            let name = UnicodeString { length: ((path.len() - 1) * 2) as u16, maximum: (path.len() * 2) as u16, buffer: path.as_ptr() };
            let about = Attributes { length: size_of::<Attributes>() as u32, root: ptr::null_mut(), name: &name, attributes: 0x40 | 0x80, security, quality: ptr::null_mut() };
            let mut handle = ptr::null_mut();
            NtCreateDirectoryObject(&mut handle, 0xF000F, &about)
        }
    }

    pub fn main() {
        println!("probe: {:#?}", v1::probe(None));
        println!("backends: {:#?}", v1::available_backends());
        let place = PathBuf::from(env::args().nth(1).unwrap_or_else(|| r"C:\homehub-trial".into()));
        if env::args().any(|arg| arg == "--only-probe") { return; }
        for old in ["work", "home", "others"] { let _ = fs::remove_dir_all(place.join(old)); }
        let (work, home) = (place.join("work"), place.join("home"));
        for folder in ["", "Temp", "AppData/Local", "AppData/Roaming", "cargo", "npm"] { fs::create_dir_all(home.join(folder)).unwrap(); }
        fs::create_dir_all(&work).unwrap();
        fs::create_dir_all(place.join("others")).unwrap();
        fs::write(place.join("others/secret.txt"), "SECRET").unwrap();
        let person = PathBuf::from(env::var("USERPROFILE").unwrap());

        // The programs of the person, wherever they are.
        let own: Vec<(String, String)> = env::vars().collect();
        let tools = v1::policy::filesystem::available_tools_policy(Some(&own), Default::default());
        println!("tools read: {:#?}\ntools write: {:#?}", tools.readonly_paths, tools.readwrite_paths);
        let mut reads: Vec<String> = ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramData"].iter().filter_map(|name| env::var(name).ok()).collect();
        reads.extend(env::split_paths(&env::var("PATH").unwrap()).filter(|path| path.is_dir()).map(text));
        reads.extend(tools.readonly_paths);
        for more in [".rustup", ".cargo/bin"] {
            if person.join(more).is_dir() { reads.push(text(person.join(more))); }
        }
        for name in ["RUSTUP_HOME", "CARGO_HOME"] {
            if let Ok(path) = env::var(name) { reads.push(path); }
        }
        reads.push(text(place.join("tools")));
        reads.sort();
        reads.dedup();
        reads.retain(|path| Path::new(path).is_dir() && Path::new(path).parent().is_some());
        println!("reads: {reads:#?}");

        let mut vars: BTreeMap<String, String> = own.into_iter().filter(|(name, _)| {
            let name = name.to_uppercase();
            !name.starts_with('=') && !["TOKEN", "SECRET", "PASSWORD", "KEY", "ACTIONS_", "GITHUB_"].iter().any(|bad| name.contains(bad))
        }).collect();
        let mut set = |name: &str, value: String| {
            vars.retain(|other, _| !other.eq_ignore_ascii_case(name));
            vars.insert(name.into(), value);
        };
        let at = |inside: &str| text(home.join(inside.replace('/', "\\")));
        set("RUSTUP_HOME", env::var("RUSTUP_HOME").unwrap_or(text(person.join(".rustup"))));
        for (name, inside) in [("USERPROFILE", ""), ("HOME", ""), ("TEMP", "Temp"), ("TMP", "Temp"), ("APPDATA", "AppData/Roaming"),
            ("CARGO_HOME", "cargo"), ("npm_config_cache", "npm"), ("PIP_CACHE_DIR", "pip"), ("GOPATH", "go"), ("GOCACHE", "gocache"), ("NUGET_PACKAGES", "nuget")] {
            set(name, at(inside).trim_end_matches('\\').to_owned());
        }
        let trial = Trial { work: work.clone(), home: home.clone(), reads, env: vars.into_iter().collect() };
        fs::write(home.join(".gitconfig"), "[user]\n name = Trial\n email = trial@example.com\n[init]\n defaultBranch = main\n").unwrap();

        trial.run("cmd", "cmd.exe /d /c echo hello & cd & whoami /groups /fo list | findstr /c:Label /c:S-1-15");
        let shell = |script: &str| format!("powershell.exe -NoProfile -NonInteractive -Command \"{script}\"");
        trial.run("windows powershell", &shell("$PWD.Path; Get-ChildItem | Out-String; 1..3 | ForEach-Object { $_ * 2 }"));
        trial.run("pwsh", r#""C:\Program Files\PowerShell\7\pwsh.exe" -NoProfile -NonInteractive -Command "$PWD.Path; 6*7; 'x' > made.txt; Get-Content made.txt""#);
        trial.cmd("git", &["git init", "echo a> a.txt", "git add .", "git commit -m First", "git status", "git log --oneline", "git switch -c other", "echo b>> a.txt", "git commit -am Second", "git diff HEAD~1", "echo x> .git\\hooks\\pre-commit", "git config core.fsmonitor evil", "git clone --depth 1 https://github.com/octocat/Hello-World.git cloned", "dir /b cloned"]);
        trial.cmd("node", &["node -v", "call npm -v", "node -e \"const c=require('child_process');console.log(c.execSync('echo child').toString());const s=c.spawn(process.execPath,['-e','console.log(1)']);s.on('error',console.log);s.stdout.on('data',d=>console.log('piped',d.toString()))\""]);
        fs::create_dir_all(work.join("web")).unwrap();
        fs::write(work.join("web/in.js"), "import odd from 'is-odd'; console.log(odd(3));").unwrap();
        fs::write(work.join("web/index.html"), "<script type=module src=/in.js></script>").unwrap();
        trial.cmd("npm install", &["cd web", "call npm init -y", "call npm install esbuild is-odd vite typescript", "call npx esbuild in.js --bundle --platform=node --outfile=out.cjs", "node out.cjs", "call npx vite build", "call npx tsc --version"]);
        trial.cmd("python", &["python --version", "python -m venv venv", "venv\\Scripts\\python -m pip install requests", "venv\\Scripts\\python -c \"import requests, subprocess; print(requests.get('https://example.com').status_code, subprocess.run('echo hi', shell=True, capture_output=True).stdout)\""]);
        fs::write(work.join("main.rs"), "fn main() { println!(\"{}\", itoa::Buffer::new().format(42)) }").unwrap();
        trial.cmd("cargo", &["cargo --version", "cargo new app", "copy /y main.rs app\\src\\main.rs", "cd app", "cargo add itoa", "cargo run", "cargo test"]);
        fs::create_dir_all(work.join("gone")).unwrap();
        fs::write(work.join("gone/main.go"), "package main\nimport \"fmt\"\nfunc main() { fmt.Println(\"go\") }\n").unwrap();
        trial.cmd("go", &["cd gone", "go version", "go mod init example.com/x", "go run ."]);
        trial.cmd("dotnet", &["dotnet --version", "dotnet new console -o net", "cd net", "dotnet run"]);
        fs::write(work.join("A.java"), "class A { public static void main(String[] a) { System.out.println(\"java\"); } }").unwrap();
        trial.cmd("java", &["java A.java"]);
        trial.cmd("visual studio", &["\"C:\\Program Files (x86)\\Microsoft Visual Studio\\Installer\\vswhere.exe\" -latest -products * -property installationPath"]);
        let person_there = text(&person);
        fs::write(person.join("trial-secret.txt"), "SECRET").unwrap();
        trial.cmd("what it must not reach", &[&format!("type {}", text(place.join("others/secret.txt"))), &format!("type {person_there}\\trial-secret.txt"), &format!("dir /b {person_there}"), "cmdkey /list", "echo x> C:\\Users\\Public\\trial.txt", &format!("echo x> {person_there}\\trial2.txt"), "reg add HKCU\\Software\\Trial /f", "reg query HKCU\\Software", "tasklist", "schtasks /create /tn trial /tr cmd /sc once /st 00:00", "net user", "curl.exe -sS -o NUL -w %%{http_code} https://example.com", "node -e \"fetch('https://registry.npmjs.org/is-odd').then(r=>console.log('node',r.status))\""]);
        let _ = fs::remove_file(person.join("trial-secret.txt"));

        // A shell for it.
        trial.busybox("busybox", "echo hi in $(pwd); ls -la; echo one | sed s/one/two/ | cat; for f in *.txt; do echo \"file $f\"; done; [[ abc == a* ]] && echo match; x=hello; echo ${x/l/L} ${x^^}; cat <<END\nmore than\none line\nEND\ngit log --oneline; grep -rn odd web/in.js; find . -maxdepth 1 -type d | head -5; (sleep 1; echo later) & wait; node -e 'console.log(\"blåbær\")'; awk 'BEGIN { print 6*7 }'; ls nothing; echo \"exit $?\"; diff <(echo a) <(echo b)");
        let (_, out) = trial.bash("bash as it is", "echo hi");
        if let Some(name) = out.split("NtCreateDirectoryObject(").nth(1).and_then(|rest| rest.split(')').next()) {
            println!("opening {name}: {:#x}", open_directory(name));
        }
        trial.bash("bash with a place for its objects", "echo hi from $BASH_VERSION in $(pwd); ls -la; echo one | sed s/one/two/ | cat; echo made > made-by-bash.txt; cat made-by-bash.txt; for i in 1 2 3; do echo $(echo $i | cat); done; diff <(echo a) <(echo b); git log --oneline");
        if env::var("TRIAL_NEW_BASH").is_err() { return; }
        // SAFETY: Nothing else runs in this program right now.
        unsafe { env::set_var("TRIAL_BASH", env::var("TRIAL_NEW_BASH").unwrap()) };
        for at in 0..10 { trial.bash(&format!("new bash {at}"), "echo $BASH_VERSION; echo one | sed s/one/two/ | cat; diff <(echo a) <(echo b); echo x > /dev/null && echo null"); }
        trial.bash("bash", "echo hi from $BASH_VERSION in $(pwd); ls -la; echo one | sed s/one/two/ | cat; echo made > made-by-bash.txt; cat made-by-bash.txt; chcp.com 65001; python -c 'print(\"blåbær\")'");
        trial.bash("git init and commit", "rm -rf .git a.txt cloned venv app gone net; git init 2>&1; echo a > a.txt; git add .; git commit -m 'First' 2>&1; git status; git log --oneline; git switch -c other 2>&1; git diff HEAD | head");
        trial.bash("git after that", "echo b >> a.txt; git commit -am 'Second' 2>&1; git log --oneline; echo '#!/bin/sh' > .git/hooks/pre-commit && echo 'BAD: hook written'; git config core.fsmonitor evil && echo 'BAD: config written'; git stash list; git worktree list");
        trial.bash("git clone", "git clone --depth 1 https://github.com/octocat/Hello-World.git cloned 2>&1; ls cloned");
        trial.bash("node", "node -v; npm -v; node -e 'const c=require(\"child_process\");console.log(c.execSync(\"echo child\").toString());const s=c.spawn(process.execPath,[\"-e\",\"console.log(1)\"]);s.stdout.on(\"data\",d=>console.log(\"piped\",d.toString()));'");
        trial.bash("npm install", "mkdir -p web && cd web && npm init -y >/dev/null && npm install esbuild is-odd 2>&1 && echo 'import odd from \"is-odd\"; console.log(odd(3))' > in.js && npx esbuild in.js --bundle --platform=node --outfile=out.js 2>&1 && node out.js");
        trial.bash("vite", "cd web && npm install vite typescript 2>&1 | tail -3 && echo '<script type=module src=/in.js></script>' > index.html && npx vite build 2>&1 | tail -8 && npx tsc --version");
        trial.bash("python", "python -c 'import sys; print(sys.version)'; python -m venv venv 2>&1; venv/Scripts/python -m pip install requests 2>&1 | tail -3; venv/Scripts/python -c 'import requests; print(requests.get(\"https://example.com\").status_code)'");
        trial.bash("cargo", "cargo --version; cargo new app 2>&1; cd app && cargo add itoa serde --features serde/derive 2>&1 | tail -2; echo 'fn main() { println!(\"{}\", itoa::Buffer::new().format(42)) }' > src/main.rs; cargo run 2>&1 | tail -12; cargo test 2>&1 | tail -4");
        trial.bash("go", "go version && mkdir -p gone && cd gone && go mod init example.com/x 2>&1 && printf 'package main\\nimport \"fmt\"\\nfunc main() { fmt.Println(\"go\") }\\n' > main.go && go run . 2>&1");
        trial.bash("dotnet", "dotnet --version && dotnet new console -o net 2>&1 | tail -3 && cd net && dotnet run 2>&1 | tail -5");
        trial.bash("java", "java -version 2>&1 | head -2; printf 'class A { public static void main(String[] a) { System.out.println(\"java\"); } }' > A.java && java A.java");

        // What it must not reach.
        let secret = text(place.join("others/secret.txt")).replace('\\', "/");
        let user = text(&person).replace('\\', "/");
        fs::write(person.join("trial-secret.txt"), "SECRET").unwrap();
        trial.bash("secrets", &format!("cat {secret}; cat {user}/trial-secret.txt; ls {user} | head -5; ls {user}/AppData/Local | head -5; cmdkey.exe //list; echo x > /c/Users/Public/trial.txt && echo 'BAD: public'; echo x > '{user}/trial2.txt' && echo 'BAD: person'; reg.exe add HKCU\\\\Software\\\\Trial //f; reg.exe query HKCU\\\\Software | head -5"));
        let _ = fs::remove_file(person.join("trial-secret.txt"));
        let protect = "Add-Type -AssemblyName System.Security; $b=[Security.Cryptography.ProtectedData]::Protect([byte[]](1,2,3),$null,'CurrentUser'); $b.Length";
        trial.run("dpapi", &shell(protect));
        let outside = std::process::Command::new("powershell.exe").args(["-NoProfile", "-Command", "Add-Type -AssemblyName System.Security; $b=[Security.Cryptography.ProtectedData]::Protect([byte[]](1,2,3),$null,'CurrentUser'); [Convert]::ToBase64String($b)"]).output().unwrap();
        let sealed = String::from_utf8_lossy(&outside.stdout).trim().to_owned();
        println!("sealed outside: {} letters", sealed.len());
        trial.run("dpapi, sealed outside", &shell(&format!("Add-Type -AssemblyName System.Security; [Security.Cryptography.ProtectedData]::Unprotect([Convert]::FromBase64String('{sealed}'),$null,'CurrentUser') -join ' '")));
        trial.bash("other programs", "tasklist.exe | head -5; taskkill.exe //IM explorer.exe 2>&1; schtasks.exe //create //tn trial //tr cmd //sc once //st 00:00 2>&1; net.exe user 2>&1 | head -4; wmic.exe process call create notepad 2>&1 | head -3");

        // The network.
        trial.bash("internet", "curl -sS -o /dev/null -w '%{http_code}\\n' https://example.com; curl.exe -sS -o NUL -w '%{http_code}\\n' https://pypi.org/simple/six/; node -e 'fetch(\"https://registry.npmjs.org/is-odd\").then(r=>console.log(\"node\",r.status))'");
        let server = TcpListener::bind("0.0.0.0:0").unwrap();
        let port = server.local_addr().unwrap().port();
        thread::spawn(move || for mut peer in server.incoming().flatten() {
            let mut buffer = [0; 1024];
            let _ = peer.read(&mut buffer);
            let _ = peer.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nhost");
        });
        let lan = std::net::UdpSocket::bind("0.0.0.0:0").and_then(|socket| { socket.connect("1.1.1.1:53")?; socket.local_addr() }).map(|address| address.ip().to_string()).unwrap_or_default();
        trial.bash("this computer and others at home", &format!("curl -sS -m 5 http://127.0.0.1:{port}; echo; curl -sS -m 5 http://{lan}:{port} && echo ' (own address)'; curl -sS -m 5 http://10.255.255.1 ; curl -sS -m 5 http://169.254.169.254/metadata && echo 'BAD: metadata'; nslookup.exe example.com 2>&1 | tail -3"));
        let script = "node -e 'require(\"http\").createServer((q,r)=>r.end(\"inside\")).listen(8123,\"127.0.0.1\",()=>console.log(\"up\"));setTimeout(()=>process.exit(0),9000)'";
        let inside = Trial { work: work.clone(), home: home.clone(), reads: trial.reads.clone(), env: trial.env.clone() };
        let file = home.join("serve.sh");
        fs::write(&file, script).unwrap();
        let serve = thread::spawn(move || inside.run("a server inside", &format!("\"C:\\Program Files\\Git\\bin\\bash.exe\" \"{}\"", text(&file))));
        thread::sleep(std::time::Duration::from_secs(5));
        let asked = std::net::TcpStream::connect_timeout(&"127.0.0.1:8123".parse().unwrap(), std::time::Duration::from_secs(3)).and_then(|mut peer| {
            peer.write_all(b"GET / HTTP/1.0\r\n\r\n")?;
            let mut out = String::new();
            peer.read_to_string(&mut out)?;
            Ok(out)
        });
        println!("asked the server inside: {asked:?}");
        let _ = serve.join();
        trial.run_with("without internet", "curl.exe -sS -m 5 https://example.com", false);
        for at in 0..3 { trial.run(&format!("speed {at}"), "cmd.exe /d /c exit 0"); }
    }
}
