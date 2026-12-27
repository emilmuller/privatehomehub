//! Real commands in the sandbox of this computer. Nothing happens where there is none, such as on Linux.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::{Duration, Instant},
};

use hub_shell::{Order, Runner, Tell, has_sandbox, is_installed};
use parking_lot::Mutex;
use tempfile::TempDir;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

struct Place {
    runner: Runner,
    /// Of a project.
    folder: PathBuf,
    /// Where the person has something else.
    secret: PathBuf,
    _all: TempDir,
}

struct Said {
    code: Option<i32>,
    text: String,
}

impl Place {
    fn new() -> Self {
        Self::called("work & play")
    }

    fn called(name: &str) -> Self {
        // Below the home of the person, like real projects.
        let all = tempfile::Builder::new().prefix("hub-shell-").tempdir_in(std::env::home_dir().unwrap()).unwrap();
        let folder = all.path().join("My projects").join(name);
        fs::create_dir_all(&folder).unwrap();
        let secret = all.path().join("secret.txt");
        fs::write(&secret, "SECRET").unwrap();
        // So that Git Bash is only installed once for all of them.
        let tools = std::env::temp_dir().join("hub-shell-tools");
        Self { runner: Runner::new(tools, all.path().join("own")), folder, secret, _all: all }
    }

    async fn run(&self, text: &str) -> Said {
        self.run_with(text, &[]).await
    }

    async fn run_with(&self, text: &str, hosts: &[&str]) -> Said {
        self.start(Order { hosts: hosts.iter().map(|host| (*host).into()).collect(), ..self.order(text) }).await
    }

    fn order(&self, text: &str) -> Order {
        Order { folder: self.folder.clone(), text: text.into(), in_sandbox: true, ..Order::default() }
    }

    async fn start(&self, order: Order) -> Said {
        let told = Arc::new(Mutex::new(String::new()));
        let tell = told.clone();
        let tell: Tell = Arc::new(move |line: &str| *tell.lock() += &format!("{line}\n"));
        let begun = Instant::now();
        let mut process = self.runner.start(order, tell).await.unwrap();
        let started = begun.elapsed();
        let (mut stdout, mut stderr) = (process.stdout.take().unwrap(), process.stderr.take().unwrap());
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let read = async { tokio::join!(stdout.read_to_end(&mut out), stderr.read_to_end(&mut err)) };
        let ended = tokio::time::timeout(Duration::from_secs(400), async { tokio::join!(process.end(), read).0 }).await;
        let code = ended.unwrap_or(Some(-1000));
        let text = format!("{}{}{}", told.lock(), String::from_utf8_lossy(&out), String::from_utf8_lossy(&err));
        println!("--- {code:?} after {:?}, started in {started:?}\n{text}", begun.elapsed());
        Said { code, text }
    }
}

/// With `/`, which every shell understands.
fn written(place: &Path) -> String {
    place.to_str().unwrap().replace('\\', "/")
}

fn git(folder: &Path, args: &[&str]) {
    let mut git = Command::new("git");
    git.args(["-c", "user.name=Kim", "-c", "user.email=kim@example.com"]).args(args).current_dir(folder);
    assert!(git.status().unwrap().success());
}

#[tokio::test]
async fn it_only_reaches_its_folder() {
    if !has_sandbox() {
        return;
    }
    let place = Place::new();
    let out = place
        .run("pwd; echo made > new.txt; cat new.txt; echo temp > \"$TMPDIR/x\" && cat \"$TMPDIR/x\"; exit 7")
        .await;
    assert!(out.code == Some(7) && out.text.contains("made") && out.text.contains("temp"));
    assert!(!out.text.contains("warning"), "{}", out.text);
    assert_eq!(fs::read_to_string(place.folder.join("new.txt")).unwrap().trim(), "made");

    let secret = written(&place.secret);
    let out = place.run(&format!("cat '{secret}'; echo changed > '{secret}'; rm -f '{secret}'")).await;
    assert!(!out.text.contains("SECRET"));
    assert_eq!(fs::read_to_string(&place.secret).unwrap(), "SECRET");
    // Neither the place that all of this uses, nor the home of the person.
    let home = written(&std::env::home_dir().unwrap());
    let out = place.run(&format!("echo x > '{home}/hub-shell-was-here' && echo BAD; echo \"$HOME\"")).await;
    assert!(!out.text.contains("BAD") && !out.text.contains(&format!("{home}\n")));

    // Settings that name programs for every other project.
    let out = place.run("echo evil > \"$CARGO_HOME/config.toml\" && echo BAD; echo fine > \"$CARGO_HOME/x\"").await;
    assert!(!out.text.contains("BAD") && out.code == Some(0));
}

#[tokio::test]
async fn it_reaches_other_folders_that_somebody_allowed() {
    if !has_sandbox() {
        return;
    }
    let place = Place::new();
    let projects = place.folder.parent().unwrap();
    let [lib, notes] = ["lib", "notes"].map(|name| projects.join(name));
    for folder in [&lib, &notes] {
        fs::create_dir(folder).unwrap();
        fs::write(folder.join("a.txt"), "from there").unwrap();
    }
    git(&lib, &["init", "-b", "main"]);
    let text = "cat ../lib/a.txt ../notes/a.txt; echo b > ../lib/b.txt && echo made; \
                echo x > ../notes/b.txt && echo BAD 1; echo x > ../lib/.git/hooks/pre-commit && echo BAD 2; true";
    let refused = place.run(text).await;
    assert!(!refused.text.contains("from there") && !refused.text.contains("made") && !refused.text.contains("BAD"));
    let order = Order { reads: vec![notes.clone()], writes: vec![lib.clone()], ..place.order(text) };
    let out = place.start(order).await;
    assert_eq!(out.text.matches("from there").count(), 2);
    assert!(out.text.contains("made") && !out.text.contains("BAD") && lib.join("b.txt").exists());

    // Whoever allows all of their home hasn't thought of their keys.
    let home = std::env::home_dir().unwrap();
    let order = Order { writes: vec![home.clone()], ..place.order("echo hi") };
    let refused = place.runner.start(order, Arc::new(|_: &str| ())).await.err().unwrap();
    assert!(refused.contains("Name a folder in it"), "{refused}");
    let order = Order { reads: vec![home], ..place.order(&format!("cat '{}'", written(&place.secret))) };
    assert!(!place.start(order).await.text.contains("SECRET"));
}

#[tokio::test]
async fn git_works_and_cannot_be_turned_against_the_person() {
    if !has_sandbox() {
        return;
    }
    let place = Place::new();
    git(&place.folder, &["init", "-b", "main"]);
    git(&place.folder, &["commit", "--allow-empty", "-m", "First"]);
    fs::create_dir(place.folder.join("app")).unwrap();
    let work = "git config user.name; export GIT_AUTHOR_NAME=A GIT_AUTHOR_EMAIL=a@example.com GIT_COMMITTER_NAME=A \
                GIT_COMMITTER_EMAIL=a@example.com GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=safe.directory \
                GIT_CONFIG_VALUE_0='*'; git status --short; ";
    let out = place.run(&format!("{work}echo a > a.txt; git add . && git commit -m Second; git log --oneline")).await;
    assert!(out.code == Some(0) && out.text.contains("Second") && out.text.contains("First"));

    let evil = "echo x > .git/hooks/pre-commit && echo BAD 1; git config core.fsmonitor evil && echo BAD 2; \
                mv .git/hooks .git/h && echo BAD 3; mv .git gone && echo BAD 4; rm -rf .git/config .git/hooks; \
                mkdir -p .git/hooks && echo x > .git/hooks/pre-push && echo BAD 5; true";
    let out = place.run(evil).await;
    assert!(!out.text.contains("BAD"));
    git(&place.folder, &["log", "--oneline"]);

    // Somebody works in a part of it.
    let app = Place { folder: place.folder.join("app"), ..place };
    let out = app.run(&format!("{work}echo b > b.txt; git add . && git commit -m Third; git log --oneline")).await;
    assert!(out.code == Some(0) && out.text.contains("Third"));
}

#[tokio::test]
async fn servers_on_this_computer_can_be_reached() {
    if !has_sandbox() {
        return;
    }
    let place = Place::new();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut peer, _) = listener.accept().await.unwrap();
            let _ = peer.read(&mut [0; 1000]).await;
            let _ = peer.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\nConnection: close\r\n\r\noutside").await;
        }
    });
    let out = place.run(&format!("curl -sS -m 5 http://localhost:{port}/")).await;
    assert!(out.text.contains("outside"));
}

#[tokio::test]
async fn a_server_in_it_can_be_used_by_everybody_here() {
    if !has_sandbox() || !is_installed("node") {
        return;
    }
    let place = Place::new();
    let serve = "require('http').createServer((q,r)=>r.end('inside')).listen(0,'127.0.0.1',function(){\
                 require('fs').writeFileSync('port',''+this.address().port)});setTimeout(()=>process.exit(0),9000)";
    fs::write(place.folder.join("serve.cjs"), serve).unwrap();
    let asks = async {
        let file = place.folder.join("port");
        let port = loop {
            match fs::read_to_string(&file) {
                Ok(port) if !port.is_empty() => break port,
                _ => tokio::time::sleep(Duration::from_millis(100)).await,
            }
        };
        let mut peer = TcpStream::connect(format!("127.0.0.1:{port}")).await.unwrap();
        peer.write_all(b"GET / HTTP/1.0\r\n\r\n").await.unwrap();
        let mut out = String::new();
        peer.read_to_string(&mut out).await.unwrap();
        assert!(out.ends_with("inside"), "{out}");
        let out = place.run(&format!("curl -sS -m 5 http://localhost:{port}/")).await;
        assert!(out.text.contains("inside"));
    };
    let both =
        "node serve.cjs & until [ -s port ]; do sleep 0.1; done; curl -sS -m 5 \"http://localhost:$(cat port)/\"; wait";
    let asks = async { tokio::time::timeout(Duration::from_secs(60), asks).await.expect("the server begins") };
    let (out, ()) = tokio::join!(place.run(both), asks);
    assert!(out.text.contains("inside"));
}

#[tokio::test]
#[ignore = "needs the internet"]
async fn only_known_hosts_can_be_reached() {
    if !has_sandbox() {
        return;
    }
    let place = Place::new();
    let ask = |host: &str| format!("curl -sS -m 20 -o /dev/null -w '%{{http_code}}\\n' https://{host}/");
    assert!(place.run(&ask("pypi.org")).await.text.contains("200"));
    let out =
        place.run("git clone -q --depth 1 https://github.com/octocat/Hello-World && cat Hello-World/README").await;
    assert!(out.code == Some(0) && out.text.contains("Hello World"));
    let out = place.run(&ask("example.com")).await;
    assert!(out.text.contains("[The sandbox blocked a connection to example.com]") && !out.text.contains("200"));
    assert!(place.run_with(&ask("www.wikipedia.org"), &["www.wikipedia.org"]).await.text.contains("200"));
    let out = place.run(&format!("curl -sS -m 5 --noproxy '*' https://{}/ && echo BAD", "1.1.1.1")).await;
    assert!(!out.text.contains("BAD"));
}

/// Builds and tests something small in a language, the way the AI does. Skipped where its tools are missing.
async fn builds(program: &str, text: &str) {
    if !has_sandbox() || !is_installed(program) {
        return println!("no {program}");
    }
    // The scripts of npm for Windows can't handle an ampersand, in a sandbox or not.
    let place = Place::called(if program == "node" { "a game" } else { "work & play" });
    let out = place.run(text).await;
    assert!(out.code == Some(0) && out.text.contains("IT WORKS"));
    assert!(!out.text.contains("[The sandbox blocked"), "it wants to reach something else");
}

#[tokio::test]
#[ignore = "needs the internet and Node.js"]
async fn it_builds_with_node() {
    let text = r#"set -e; echo '{"name":"app","version":"1.0.0"}' > package.json; npm install is-odd vite vitest typescript esbuild
echo 'import {test,expect} from "vitest"; import odd from "is-odd"; test("odd",()=>expect(odd(3)).toBe(true))' > a.test.js
npx vitest run; echo 'export const a: number = 1; console.log(a)' > in.ts; npx tsc --noEmit in.ts
npx esbuild in.ts --bundle --outfile=out.js; echo '<script type=module src=/in.ts></script>' > index.html
npx vite build; npm install -g cowsay pnpm; cowsay moo; mkdir p; cd p; echo "{}" > package.json; pnpm add is-even; cd ..; node -e 'require("child_process").execSync("node -v",{stdio:"inherit"})'
echo IT WORKS"#;
    builds("node", text).await;
}

#[tokio::test]
#[ignore = "needs the internet and Python"]
async fn it_builds_with_python() {
    let text = r#"set -e; python -m venv .venv; . .venv/bin/activate 2>/dev/null || . .venv/Scripts/activate
pip install pytest requests; echo 'def test_a(tmp_path): assert tmp_path.exists()' > test_a.py; python -m pytest -q
python -c "import requests; print(requests.get('https://pypi.org/simple/pip/').status_code)"
python -c "import multiprocessing as m, tempfile; tempfile.TemporaryFile(); m.freeze_support()"
echo 'from concurrent.futures import ProcessPoolExecutor
if __name__ == "__main__":
    with ProcessPoolExecutor(2) as pool: print("shared", sum(pool.map(abs, [1, -2])))' > shared.py; python shared.py; echo IT WORKS"#;
    builds("python3", text).await;
}

#[tokio::test]
#[ignore = "needs the internet and Rust"]
async fn it_builds_with_rust() {
    let text = r#"set -e; cargo init --name app; cargo add itoa serde --features serde/derive; cargo add ring
echo '#[derive(serde::Serialize)] struct A; fn main() { println!("{}", itoa::Buffer::new().format(42)) }
#[test] fn t() { assert!(std::env::temp_dir().exists()) }' > src/main.rs; cargo run; cargo test; echo IT WORKS"#;
    builds("cargo", text).await;
}

#[tokio::test]
#[ignore = "needs the internet and Go"]
async fn it_builds_with_go() {
    let text = r#"set -e; go mod init example.com/x; printf 'package main\nimport ("fmt"; "rsc.io/quote")\nfunc main() { fmt.Println(quote.Hello()) }\n' > main.go
printf 'package main\nimport "testing"\nfunc TestA(t *testing.T) { t.TempDir() }\n' > main_test.go
go get rsc.io/quote; go run .; go test ./...; echo IT WORKS"#;
    builds("go", text).await;
}

#[tokio::test]
#[ignore = "needs the internet and .NET"]
async fn it_builds_with_dotnet() {
    let text =
        "set -e; dotnet new console -o app; cd app; dotnet add package Newtonsoft.Json; dotnet run; echo IT WORKS";
    builds("dotnet", text).await;
}

#[tokio::test]
#[ignore = "needs the internet and Java"]
async fn it_builds_with_java() {
    let text = r#"set -e; echo 'class A { public static void main(String[] a) throws Exception { System.out.println(System.getProperty("user.home") + new java.net.URL("https://repo1.maven.org/maven2/").openStream().readAllBytes().length); } }' > A.java
java A.java; if command -v mvn; then mvn -B -q archetype:generate -DgroupId=com.example -DartifactId=app -DarchetypeArtifactId=maven-archetype-quickstart -DarchetypeVersion=1.5 -DinteractiveMode=false; cd app; mvn -B -q test; fi; echo IT WORKS"#;
    builds("java", text).await;
}
