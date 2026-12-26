//! Tries what works in the sandbox for commands.
use hub_sandbox::Program;
use std::{collections::BTreeMap, env, ffi::OsString, fs, path::{Path, PathBuf}, time::{Duration, Instant}};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Trial { work: PathBuf, home: PathBuf, reads: Vec<PathBuf>, keeps: Vec<PathBuf>, env: BTreeMap<String, String>, bash: PathBuf }

impl Trial {
    async fn bash(&self, name: &str, script: &str, more: &[(&str, &str)]) -> (Option<i32>, String) {
        let mut env = self.env.clone();
        for (name, value) in more { env.insert(name.to_string(), value.to_string()); }
        self.run(name, &self.bash, &["-c", script], env).await
    }

    async fn run(&self, name: &str, file: &Path, args: &[&str], env: BTreeMap<String, String>) -> (Option<i32>, String) {
        let begun = Instant::now();
        let program = Program {
            name: "trial".into(), file: file.into(), args: args.iter().map(OsString::from).collect(),
            envs: env.into_iter().map(|(name, value)| (name.into(), value.into())).collect(),
            folder: self.work.clone(), reads: self.reads.clone(), writes: vec![self.work.clone(), self.home.clone()],
            keeps: self.keeps.clone(), reaches_computer: true, has_stdin: false,
        };
        let mut running = match program.start() { Ok(running) => running, Err(error) => { println!("\n=== {name}: CANNOT START {error}"); return (None, String::new()) } };
        let started = begun.elapsed();
        let (mut out, mut err) = (running.stdout.take().unwrap(), running.stderr.take().unwrap());
        let reading = tokio::spawn(async move { let mut a = Vec::new(); let mut b = Vec::new(); let _ = tokio::join!(out.read_to_end(&mut a), err.read_to_end(&mut b)); (String::from_utf8_lossy(&a).into_owned(), String::from_utf8_lossy(&b).into_owned()) });
        let code = match tokio::time::timeout(Duration::from_secs(240), running.end()).await { Ok(code) => code, Err(_) => { running.stop(); Some(-99) } };
        let (out, err) = reading.await.unwrap();
        println!("\n=== {name}: {code:?} after {} ms, started in {} ms", begun.elapsed().as_millis(), started.as_millis());
        for (mark, text) in [(' ', &out), ('!', &err)] {
            let lines: Vec<_> = text.lines().collect();
            for line in lines.iter().skip(lines.len().saturating_sub(40)) { println!(" {mark}{line}"); }
        }
        (code, out)
    }
}

#[tokio::main]
async fn main() {
    println!("possible: {} for commands: {}", hub_sandbox::is_possible(), hub_sandbox::is_possible_for_commands());
    let person = PathBuf::from(env::var("USERPROFILE").unwrap());
    let work = person.join("Documents").join("My projects").join("work");
    let home = person.join("AppData").join("Local").join("homehub-trial");
    for folder in [work.clone(), home.join("Temp"), home.join("AppData").join("Local"), home.join("AppData").join("Roaming"), home.join("cargo")] { fs::create_dir_all(folder).unwrap(); }
    let bash = PathBuf::from(env::var("TRIAL_NEW_BASH").unwrap());
    let mut reads: Vec<PathBuf> = ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramData"].iter().filter_map(|name| env::var_os(name)).map(PathBuf::from).collect();
    for path in env::split_paths(&env::var("PATH").unwrap()).filter(|path| path.is_dir()) {
        if path.file_name().is_some_and(|name| ["bin", "scripts"].contains(&name.to_string_lossy().to_lowercase().as_str())) { reads.push(path.parent().unwrap().into()); }
        reads.push(path);
    }
    reads.extend([person.join(".rustup"), person.join(".cargo").join("bin"), bash.parent().unwrap().parent().unwrap().into()]);
    reads.retain(|path| path.is_dir() && path.parent().is_some() && !person.starts_with(path));
    println!("reads: {reads:?}");
    let mut vars: BTreeMap<String, String> = env::vars().filter(|(name, _)| !name.starts_with('=') && !["TOKEN", "SECRET", "KEY", "ACTIONS_", "GITHUB_"].iter().any(|bad| name.to_uppercase().contains(bad))).collect();
    let mut set = |name: &str, value: &Path| { vars.retain(|other, _| !other.eq_ignore_ascii_case(name)); vars.insert(name.into(), value.to_string_lossy().into_owned()); };
    set("RUSTUP_HOME", &person.join(".rustup"));
    set("USERPROFILE", &home); set("HOME", &home); set("CARGO_HOME", &home.join("cargo")); set("APPDATA", &home.join("AppData").join("Roaming"));
    set("LOCALAPPDATA", &home.join("AppData").join("Local")); set("TEMP", &home.join("Temp")); set("TMP", &home.join("Temp"));
    let mut trial = Trial { work: work.clone(), home: home.clone(), reads, keeps: vec![], env: vars, bash };
    let look = "echo \"TEMP=$TEMP TMP=$TMP LOCALAPPDATA=$LOCALAPPDATA APPDATA=$APPDATA USERPROFILE=$USERPROFILE\"; cygpath -w /tmp; ls -d /tmp; echo x > /tmp/x && echo can write; ls \"$LOCALAPPDATA\"; cmd.exe //c set | grep -iE '^(TEMP|TMP|LOCALAPPDATA|HOMEHUB)'";
    trial.bash("as it is", look, &[]).await;
    trial.bash("without the three", look, &[("TEMP", ""), ("TMP", ""), ("LOCALAPPDATA", "")]).await;
    trial.bash("without TEMP and TMP", look, &[("TEMP", ""), ("TMP", "")]).await;
    trial.bash("without LOCALAPPDATA", look, &[("LOCALAPPDATA", "")]).await;
    let temp = home.join("Temp").to_string_lossy().into_owned();
    trial.bash("without the three, home is Temp", look, &[("TEMP", ""), ("TMP", ""), ("LOCALAPPDATA", ""), ("USERPROFILE", &temp)]).await;
    // Another way to say them.
    let mut env = trial.env.clone();
    env.insert("HOMEHUB_TEMP".into(), temp.clone());
    env.insert("HOMEHUB_START".into(), format!("\"{}\" -c \"echo $TEMP; eval -- \\\"$HOMEHUB_COMMAND\\\"\"", trial.bash.display()));
    env.insert("HOMEHUB_COMMAND".into(), look.into());
    let cmd = PathBuf::from(r"C:\Windows\System32\cmd.exe");
    trial.run("through cmd, delayed", &cmd, &["/v:on", "/d", "/c", "set", "TEMP=!HOMEHUB_TEMP!&&", "set", "TMP=!HOMEHUB_TEMP!&&", "!HOMEHUB_START!"], env.clone()).await;
    trial.run("through cmd, percent", &cmd, &["/d", "/c", "set", "TEMP=%HOMEHUB_TEMP%&&", "set", "TMP=%HOMEHUB_TEMP%&&", "%HOMEHUB_START%"], env).await;

    let look = "for p in python node java go cargo dotnet pwsh; do echo \"$p: $(which $p) $($p --version 2>&1 | head -1)\"; done; python -c 'import ssl, sqlite3, json; print(6*7)'; java -version 2>&1 | head -2; npm --version";
    trial.bash("programs", look, &[]).await;
    trial.bash("git", "git init 2>&1; git config user.name T; git config user.email t@example.com; echo a > a.txt; git add a.txt; git commit -m First 2>&1", &[("GIT_CONFIG_COUNT", "1"), ("GIT_CONFIG_KEY_0", "safe.directory"), ("GIT_CONFIG_VALUE_0", "*")]).await;
    trial.keeps = vec![work.join(".git").join("config"), work.join(".git").join("hooks")];
    trial.bash("git after that", "echo b >> a.txt; git commit -am 'Second' 2>&1; git switch -c other 2>&1; git log --oneline; echo '#!/bin/sh' > .git/hooks/pre-commit && echo 'BAD: hook written'; git config core.fsmonitor evil && echo 'BAD: config written'; mv .git/hooks .git/hooks2 && echo 'BAD: moved'; mv .git gone && echo 'BAD: moved all'; cmd.exe //c 'move .git gone' && echo 'BAD: moved all by cmd'; rm -rf .git/hooks .git/config && echo 'BAD: removed'; ls .git", &[("GIT_CONFIG_COUNT", "1"), ("GIT_CONFIG_KEY_0", "safe.directory"), ("GIT_CONFIG_VALUE_0", "*")]).await;
    trial.keeps.clear();

    // The compiler of Visual Studio.
    let vswhere = PathBuf::from(env::var_os("ProgramFiles(x86)").unwrap()).join(r"Microsoft Visual Studio\Installer\vswhere.exe");
    let found = std::process::Command::new(vswhere).args(["-latest", "-products", "*", "-property", "installationPath", "-utf8"]).output().unwrap();
    let vs = PathBuf::from(String::from_utf8_lossy(&found.stdout).trim());
    let begun = Instant::now();
    use std::os::windows::process::CommandExt;
    let bat = vs.join(r"VC\Auxiliary\Build\vcvarsall.bat");
    let said = std::process::Command::new("cmd.exe").raw_arg(format!("/d /s /c \"\"{}\" {} >nul && set\"", bat.display(), if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" })).output().unwrap();
    let mut with_compiler: Vec<(String, String)> = String::from_utf8_lossy(&said.stdout).lines().filter_map(|line| line.split_once('=')).map(|(a, b)| (a.to_owned(), b.to_owned())).filter(|(name, value)| env::var(name).ok().as_ref() != Some(value)).collect();
    println!("compiler of {vs:?} after {:?}: {:?}", begun.elapsed(), with_compiler.iter().map(|(name, value)| format!("{name}={}", value.chars().take(80).collect::<String>())).collect::<Vec<_>>());
    let path = with_compiler.iter().find(|(name, _)| name.eq_ignore_ascii_case("PATH")).map(|(_, path)| path.clone()).unwrap_or_default();
    with_compiler.retain(|(name, _)| !name.eq_ignore_ascii_case("PATH"));
    let first: Vec<_> = path.split(';').filter(|one| one.contains("Visual Studio") || one.contains("Windows Kits")).collect();
    with_compiler.push(("FIRST".into(), first.join(";")));
    let more: Vec<_> = with_compiler.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect();
    let build = "export PATH=\"$(cygpath -p \"$FIRST\"):$PATH\"; which link.exe cl.exe; cargo new app 2>&1; cd app; time cargo build 2>&1; ./target/debug/app.exe; printf 'int main(){return 0;}' > a.c && cl.exe //nologo a.c 2>&1";
    trial.bash("cargo with the compiler", build, &more).await;
    trial.bash("cargo without it", "cd app; touch src/main.rs; cargo build 2>&1 | tail -5; reg.exe query 'HKLM\\SOFTWARE\\Microsoft\\VisualStudio\\Setup' //reg:32 2>&1 | head; ls /c/ProgramData/Microsoft/VisualStudio/Packages/_Instances", &[]).await;

    // Servers, in both directions.
    fs::write(work.join("serve.cjs"), "require('http').createServer((q,r)=>r.end('inside')).listen(+process.argv[2],process.argv[3],()=>console.log('up'));setTimeout(()=>process.exit(0),14000)").unwrap();
    let (first, second) = (trial.bash("a server inside", "node serve.cjs 8123 127.0.0.1 & node serve.cjs 8124 & node serve.cjs 8125 ::1 & wait", &[]), async {
        tokio::time::sleep(Duration::from_secs(5)).await;
        for to in ["127.0.0.1:8123", "127.0.0.1:8124", "[::1]:8124", "[::1]:8125"] {
            let asked = tokio::time::timeout(Duration::from_secs(3), async {
                let mut peer = tokio::net::TcpStream::connect(to).await?;
                peer.write_all(b"GET / HTTP/1.0\r\n\r\n").await?;
                let mut out = String::new();
                peer.read_to_string(&mut out).await?;
                std::io::Result::Ok(out.lines().last().unwrap_or_default().to_owned())
            }).await;
            println!("asked {to} from outside: {asked:?}");
        }
        trial.bash("another one asks it", "for p in 127.0.0.1:8123 localhost:8123 127.0.0.1:8124 localhost:8124 '[::1]:8125'; do echo \"$p $(curl -sS --noproxy '*' -m 3 http://$p 2>&1)\"; done", &[]).await;
    });
    tokio::join!(first, second);

    // How much slower it is.
    let begun = Instant::now();
    let _ = std::process::Command::new("cargo").args(["build", "--target-dir", "outside"]).current_dir(work.join("app")).output();
    println!("cargo build outside: {} ms", begun.elapsed().as_millis());
    let many = "mkdir -p many; time (for i in $(seq 1 400); do echo $i > many/$i; done); time (cat many/* | wc -l); time (for i in $(seq 1 40); do /usr/bin/true; done); time git status --short | wc -l";
    trial.bash("many small things", many, &[]).await;
    let begun = Instant::now();
    let out = std::process::Command::new(&trial.bash).args(["-c", many]).current_dir(&work).output().unwrap();
    println!("the same outside after {:?}: {}", begun.elapsed(), String::from_utf8_lossy(&out.stderr));
}
