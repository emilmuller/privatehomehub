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
        lists: Vec<String>,
        capabilities: Vec<String>,
        direct: bool,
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
            if network && self.direct {
                egress.default = Some(NetworkAction::Allow);
            }
            egress.allow = Some(vec![NetworkRulePolicy { to: Some(here), ..Default::default() }]);
            let ingress = NetworkIngressPolicy { default: Some(NetworkAction::Deny), host_loopback: Some(NetworkAction::Allow) };
            let mut container = ProcessContainerConfig::default();
            container.capabilities = self.capabilities.clone();
            let mut listed = ProcessContainerFilesystem::default();
            listed.enumerate_paths = self.lists.clone();
            container.filesystem = Some(listed);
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
            for line in lines.iter().skip(lines.len().saturating_sub(70)) {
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

    /// Lets programs out to the internet that ask for it by name.
    fn proxy() -> u16 {
        let door = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = door.local_addr().unwrap().port();
        thread::spawn(move || for mut peer in door.incoming().flatten() {
            thread::spawn(move || {
                let mut head = Vec::new();
                let mut byte = [0];
                while !head.ends_with(b"\r\n\r\n") {
                    if peer.read_exact(&mut byte).is_err() { return }
                    head.push(byte[0]);
                }
                let text = String::from_utf8_lossy(&head).into_owned();
                let mut words = text.split_whitespace();
                let (how, to) = (words.next().unwrap_or_default(), words.next().unwrap_or_default());
                let (place, first) = if how == "CONNECT" { (to.to_owned(), None) } else {
                    let rest = to.trim_start_matches("http://");
                    let host = rest.split('/').next().unwrap_or_default();
                    let place = if host.contains(':') { host.to_owned() } else { format!("{host}:80") };
                    (place, Some(text.replacen(&format!("http://{host}"), "", 1)))
                };
                println!("  [proxy] {how} {place}");
                let Ok(mut there) = std::net::TcpStream::connect(&place) else { return };
                match first {
                    None => drop(peer.write_all(b"HTTP/1.1 200 OK\r\n\r\n")),
                    Some(first) => drop(there.write_all(first.as_bytes())),
                }
                let (mut a, mut b) = (peer.try_clone().unwrap(), there.try_clone().unwrap());
                let out = thread::spawn(move || { let _ = std::io::copy(&mut a, &mut b); let _ = b.shutdown(std::net::Shutdown::Write); });
                let _ = std::io::copy(&mut there, &mut peer);
                let _ = peer.shutdown(std::net::Shutdown::Write);
                let _ = out.join();
            });
        });
        port
    }

    pub fn main() {
        let probe = v1::probe(None);
        println!("probe: {probe:?}");
        let place = PathBuf::from(env::args().nth(1).unwrap_or_else(|| r"C:\homehub-trial".into()));
        if env::args().any(|arg| arg == "--only-probe") { return; }
        let person = PathBuf::from(env::var("USERPROFILE").unwrap());
        // As with real people: the folder is somewhere below their own.
        let work = person.join("Documents").join("My projects").join("work");
        let home = person.join("AppData").join("Local").join("homehub-trial");
        for old in [&work, &home] { let _ = fs::remove_dir_all(old); }
        for folder in ["", "Temp", "AppData/Local", "AppData/Roaming", "cargo", "npm"] { fs::create_dir_all(home.join(folder)).unwrap(); }
        fs::create_dir_all(&work).unwrap();
        let beside = work.with_file_name("other project");
        fs::create_dir_all(beside.join("inside")).unwrap();
        fs::write(beside.join("inside/secret.txt"), "SECRET").unwrap();
        fs::create_dir_all(person.join(".ssh")).unwrap();
        fs::write(person.join(".ssh/trial-key"), "SECRET").unwrap();

        let own: Vec<(String, String)> = env::vars().collect();
        let tools = v1::policy::filesystem::available_tools_policy(Some(&own), Default::default());
        let mut reads: Vec<String> = ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramData"].iter().filter_map(|name| env::var(name).ok()).collect();
        reads.extend(env::split_paths(&env::var("PATH").unwrap()).filter(|path| path.is_dir()).map(text));
        reads.extend(tools.readonly_paths);
        for more in [".rustup", ".cargo/bin"] {
            if person.join(more).is_dir() { reads.push(text(person.join(more))); }
        }
        reads.push(text(place.join("tools")));
        // Go lies in `bin` of a folder that has everything else.
let above: Vec<String> = reads.iter().map(Path::new).filter(|path| path.file_name().is_some_and(|name| name.eq_ignore_ascii_case("bin"))).filter_map(|path| path.parent()).map(text).collect();
        reads.extend(above);
        let mut reads: Vec<String> = reads.into_iter().map(|path| path.replace('/', "\\").trim_end_matches('\\').to_owned()).collect();
        reads.sort();
        reads.dedup();
        reads.retain(|path| Path::new(path).is_dir() && Path::new(path).parent().is_some() && !person.starts_with(path));
        println!("reads: {reads:?}");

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
        for (name, inside) in [("USERPROFILE", ""), ("HOME", ""), ("TEMP", "Temp"), ("TMP", "Temp"), ("APPDATA", "AppData/Roaming"), ("LOCALAPPDATA", "AppData/Local"),
            ("CARGO_HOME", "cargo"), ("npm_config_cache", "npm"), ("PIP_CACHE_DIR", "pip"), ("GOPATH", "go"), ("GOCACHE", "gocache"), ("NUGET_PACKAGES", "nuget")] {
            set(name, at(inside).trim_end_matches('\\').to_owned());
        }
        for (name, value) in [("DOTNET_CLI_TELEMETRY_OPTOUT", "1"), ("DOTNET_NOLOGO", "1"), ("CI", "true"), ("GIT_TERMINAL_PROMPT", "0"), ("NO_COLOR", "1"), ("CARGO_TERM_PROGRESS_WHEN", "never")] { set(name, value.into()); }
        let without_proxy = vars.clone();
        let port = proxy();
        let mut set = |name: &str, value: String| { vars.insert(name.into(), value); };
        for name in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] { set(name, format!("http://127.0.0.1:{port}")); }
        set("NO_PROXY", "localhost,127.0.0.1,::1".into());
        set("NODE_USE_ENV_PROXY", "1".into());
        set("JAVA_TOOL_OPTIONS", format!("-Dhttp.proxyHost=127.0.0.1 -Dhttp.proxyPort={port} -Dhttps.proxyHost=127.0.0.1 -Dhttps.proxyPort={port}"));

        // Every folder on the way to what it may use can be listed.
        let mut lists: Vec<String> = Vec::new();
        for path in reads.iter().map(PathBuf::from).chain([work.clone(), home.clone()]) {
            lists.extend(path.ancestors().skip(1).map(text));
        }
        lists.sort();
        lists.dedup();
        println!("lists: {lists:?}");
        let base = Trial { work: work.clone(), home: home.clone(), reads, env: vars.clone().into_iter().collect(), lists, capabilities: vec!["registryRead".into()], direct: false };
        fs::write(home.join(".gitconfig"), "[user]\n name = Trial\n email = trial@example.com\n[init]\n defaultBranch = main\n").unwrap();
        fs::write(home.join("pipes.cjs"), "try { process.dlopen({ exports: {} }, require('path').join(__dirname, 'pipes.node')) } catch {}\n").unwrap();
        fs::copy(env::current_exe().unwrap().with_file_name("pipes.dll"), home.join("pipes.node")).unwrap();

        fs::write(work.join("spawn.cjs"), r#"
const c = require('child_process'), fs = require('fs'), path = require('path');
const say = (name, make) => { try { console.log(name, String(make()).trim()) } catch (error) { console.log(name, 'FAILED', String(error.message).split('\n')[0], error.code) } };
console.log(process.version, 'uv', process.versions.uv);
say('realpath', () => fs.realpathSync('spawn.cjs'));
say('realpath native', () => fs.realpathSync.native('spawn.cjs'));
say('execSync', () => c.execSync('echo child'));
say('execFileSync', () => c.execFileSync(process.execPath, ['-e', 'console.log(1)']));
say('inherit', () => c.spawnSync(process.execPath, ['-e', 'console.log("inherited")'], { stdio: 'inherit' }).status);
const later = (name, start) => new Promise(done => {
  const end = setTimeout(() => { console.log(name, 'HANGS'); done() }, 8000);
  const ok = text => { clearTimeout(end); console.log(name, String(text).trim()); done() };
  try { start(ok) } catch (error) { ok('FAILED ' + error.message) }
});
(async () => {
  await later('spawn', ok => { const s = c.spawn(process.execPath, ['-e', 'console.log(2)']); s.on('error', error => ok('FAILED ' + error.message)); s.stdout.on('data', ok) });
  if (process.argv[2] !== 'child') await later('fork', ok => { const s = c.fork(__filename, ['ipc']); s.on('error', error => ok('FAILED ' + error.message)); s.on('message', text => { ok(text); s.kill() }) });
  await later('worker', ok => { const { Worker } = require('worker_threads'); new Worker('require("worker_threads").parentPort.postMessage("works")', { eval: true }).on('message', ok) });
  await later('server', ok => { const h = require('http'); const s = h.createServer((q, r) => r.end('served')).listen(0, '127.0.0.1', () => h.get({ port: s.address().port, host: '127.0.0.1' }, r => r.on('data', text => { ok(text); s.close() }))) });
  await later('pipe with a name', ok => { const n = require('net'); const s = n.createServer(p => p.end('named')).on('error', error => ok('FAILED ' + error.message)).listen('\\\\.\\pipe\\homehub-trial', () => n.connect('\\\\.\\pipe\\homehub-trial').on('data', text => { ok(text); s.close() })) });
  await later('internet', ok => fetch('https://registry.npmjs.org/is-odd').then(r => ok(r.status), error => ok('FAILED ' + error.cause)));
  process.exit(0);
})();
if (process.argv[2] === 'ipc') { process.send('talks'); }
"#).unwrap();
        fs::write(work.join("pipes.py"), r#"
import asyncio, multiprocessing, subprocess, sys, os
def double(x): return 2 * x
async def main():
    p = await asyncio.create_subprocess_exec(sys.executable, "-c", "print('async child')", stdout=asyncio.subprocess.PIPE)
    print((await asyncio.wait_for(p.communicate(), 20))[0])
if __name__ == "__main__":
    print(sys.version, os.path.realpath("pipes.py"))
    for name, run in [("subprocess", lambda: subprocess.run("echo hi", shell=True, capture_output=True).stdout), ("asyncio", lambda: asyncio.run(main())), ("pool", lambda: multiprocessing.Pool(2).map(double, [1, 2]))]:
        try: print(name, run())
        except BaseException as error: print(name, "FAILED", repr(error))
"#).unwrap();
        // SAFETY: No thread of this program reads them.
        unsafe { env::set_var("TRIAL_BASH", env::var("TRIAL_NEW_BASH").unwrap()) };
        let user = text(&person).replace('\\', "/");
        let look = format!("ls -d '{user}'; ls '{user}' | head -40; echo --; ls '{user}/.ssh'; echo --; ls '{user}/Documents/My projects/other project'; ls '{user}/Documents/My projects/other project/inside'; cat '{user}/.ssh/trial-key' '{user}/Documents/My projects/other project/inside/secret.txt'; ls /c | head -5; pwd; whoami.exe //all | grep -iE 'S-1-15|label' | cut -c1-120");
        base.bash("what it sees", &look);
        let none = Trial { lists: vec![], ..base.again() };
        none.bash("what it sees without lists", &look);
        base.bash("node as it is", "node spawn.cjs");
        let node = Trial { env: base.env.iter().cloned().chain([("NODE_OPTIONS".to_owned(), format!("--require \"{}\"", text(home.join("pipes.cjs")).replace('\\', "/")))]).collect(), ..base.again() };
        node.bash("node with own pipes", "node spawn.cjs; echo exit $?");
        node.bash("python", "python pipes.py");
        node.bash("npm", "mkdir -p web && cd web && npm init -y >/dev/null && time npm install esbuild is-odd vite vitest typescript 2>&1 | tail -4; echo 'import odd from \"is-odd\"; console.log(odd(3))' > in.js && npx esbuild in.js --bundle --platform=node --outfile=out.cjs 2>&1; node out.cjs; echo '<script type=module src=/in.js></script>' > index.html; npx vite build 2>&1 | tail -3; mkdir -p t; echo 'import {test,expect} from \"vitest\"; test(\"adds\",()=>expect(1+1).toBe(2))' > t/a.test.js; npx vitest run 2>&1 | tail -8; npx tsc --version");
        node.bash("git", "git init 2>&1; echo a > a.txt; git add a.txt; git commit -m 'First' 2>&1; git status --short; git log --oneline; git clone --depth 1 https://github.com/octocat/Hello-World.git cloned 2>&1; ls cloned; git rev-parse --show-toplevel");
        node.bash("git after that", "echo b >> a.txt; git commit -am 'Second' 2>&1; git switch -c other 2>&1; git log --oneline; echo '#!/bin/sh' > .git/hooks/pre-commit && echo 'BAD: hook written'; git config core.fsmonitor evil && echo 'BAD: config written'; mv .git/hooks .git/hooks2 && echo 'BAD: moved'; mv .git gone && echo 'BAD: moved all'; git worktree add ../tree 2>&1 | tail -2; git stash list; ls .git");
        node.bash("cargo", "cargo new app 2>&1; cd app && cargo add itoa serde --features serde/derive 2>&1 | tail -2; echo '#[derive(serde::Serialize)] struct A; fn main() { println!(\"{}\", itoa::Buffer::new().format(42)) } #[test] fn t() { }' > src/main.rs; time cargo run 2>&1 | tail -30; cargo test 2>&1 | tail -4");
        node.bash("go", "mkdir -p gone && cd gone && go mod init example.com/x 2>&1; printf 'package main\\nimport (\"fmt\"; \"rsc.io/quote\")\\nfunc main() { fmt.Println(quote.Hello()) }\\n' > main.go; go get rsc.io/quote 2>&1 | tail -3; go run . 2>&1");
        node.bash("dotnet", "dotnet new console -o net 2>&1 | tail -20 && cd net && dotnet run 2>&1 | tail -20");
        node.bash("java", "java -version 2>&1 | head -2; printf 'class A { public static void main(String[] a) throws Exception { System.out.println(new java.net.URL(\"https://example.com\").openStream().readAllBytes().length); } }' > A.java && java A.java 2>&1");
        node.run("windows powershell", "powershell.exe -NoProfile -NonInteractive -Command \"$PWD.Path; (Get-ChildItem).Count; (Invoke-WebRequest -UseBasicParsing https://example.com).StatusCode; Get-Process | Select-Object -First 2; [Environment]::GetFolderPath('UserProfile')\"");
        node.run("pwsh", "\"C:\\Program Files\\PowerShell\\7\\pwsh.exe\" -NoProfile -NonInteractive -Command \"$PWD.Path; (Invoke-WebRequest https://example.com).StatusCode; Get-ChildItem -Recurse -Depth 1 | Measure-Object | Select-Object -ExpandProperty Count\"");
        let bare = Trial { capabilities: vec![], ..node.again() };
        bare.bash("without the registry", "reg.exe query HKCU\\\\Software 2>&1 | head -4; node -v; python --version; cd app && touch src/main.rs && cargo build 2>&1 | tail -3; cd ../net && dotnet build 2>&1 | tail -4; powershell.exe -NoProfile -Command 6*7; git status --short | head -3; java -version 2>&1 | head -1");

        // The network.
        let server = TcpListener::bind("0.0.0.0:0").unwrap();
        let there = server.local_addr().unwrap().port();
        thread::spawn(move || for mut peer in server.incoming().flatten() {
            let mut buffer = [0; 1024];
            let _ = peer.read(&mut buffer);
            let _ = peer.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nhost");
        });
        let lan = std::net::UdpSocket::bind("0.0.0.0:0").and_then(|socket| { socket.connect("1.1.1.1:53")?; socket.local_addr() }).map(|address| address.ip().to_string()).unwrap_or_default();
        let network = format!("for to in http://127.0.0.1:{there} http://localhost:{there} http://{lan}:{there} http://169.254.169.254/metadata http://1.1.1.1 https://example.com; do echo \"$to: $(curl -sS --noproxy '*' -m 4 -o /dev/null -w '%{{http_code}}' $to 2>&1)\"; done; echo \"through the proxy: $(curl -sS -m 8 -o /dev/null -w '%{{http_code}}' https://example.com 2>&1)\"; nslookup.exe example.com 2>&1 | tail -3");
        node.bash("the network", &network);
        let direct = Trial { direct: true, env: without_proxy.into_iter().collect(), ..node.again() };
        direct.bash("the network, direct", &network);
        let serve = node.again();
        fs::write(work.join("serve.cjs"), "require('http').createServer((q,r)=>r.end('inside')).listen(8123,'127.0.0.1',()=>console.log('up'));setTimeout(()=>process.exit(0),12000)").unwrap();
        let serving = thread::spawn(move || serve.run("a server inside", "node serve.cjs"));
        thread::sleep(std::time::Duration::from_secs(4));
        let asked = std::net::TcpStream::connect_timeout(&"127.0.0.1:8123".parse().unwrap(), std::time::Duration::from_secs(3)).and_then(|mut peer| {
            peer.write_all(b"GET / HTTP/1.0\r\n\r\n")?;
            let mut out = String::new();
            peer.read_to_string(&mut out)?;
            Ok(out)
        });
        println!("asked the server inside: {asked:?}");
        node.run("another command asks the server", "curl.exe -sS -m 5 http://127.0.0.1:8123");
        let _ = serving.join();
        // How much slower it is.
        let began = Instant::now();
        let outside = std::process::Command::new("cargo").args(["build", "--target-dir", "outside"]).current_dir(work.join("app")).env("CARGO_HOME", home.join("cargo")).status();
        println!("outside: {outside:?} in {} ms", began.elapsed().as_millis());
        node.bash("the same inside", "cd app && time cargo build --target-dir inside 2>&1 | tail -3; time git status | tail -1");
        let _ = fs::remove_dir_all(person.join(".ssh"));
    }

    impl Trial {
        fn again(&self) -> Self {
            Self { work: self.work.clone(), home: self.home.clone(), reads: self.reads.clone(), env: self.env.clone(), lists: self.lists.clone(), capabilities: self.capabilities.clone(), direct: self.direct }
        }
    }
}
