//! Needs the internet: it installs Python and draws a picture with it, the way the AI does.

use std::{path::Path, sync::Mutex, time::Instant};

use hub_python::{Python, Script};
use tokio::io::AsyncReadExt;

async fn run(python: &Python, folder: &Path, packages: &[&str], code: &str) -> (String, Option<i32>) {
    let packages: Vec<String> = packages.iter().map(|name| (*name).to_owned()).collect();
    let said = Mutex::new(Vec::new());
    let begun = Instant::now();
    let ready = python.prepare(&packages, |text| said.lock().unwrap().push(text.to_owned())).await.unwrap();
    println!("ready after {:?}: {:?}", begun.elapsed(), said.lock().unwrap());
    let begun = Instant::now();
    let (program, _home) = ready.script(&Script { name: "PrivateHomeHub.Test", code, folder }).unwrap();
    let mut running = program.start().unwrap();
    let mut out = String::new();
    running.stdout.take().unwrap().read_to_string(&mut out).await.unwrap();
    running.stderr.take().unwrap().read_to_string(&mut out).await.unwrap();
    let code = running.end().await;
    println!("over after {:?}: {code:?} {out}", begun.elapsed());
    (out, code)
}

#[tokio::test]
async fn it_installs_itself_and_draws() {
    let place = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let python = Python::new(place.path().join("python"));
    let (out, code) = run(&python, folder.path(), &[], "import sys; print(sys.version); sys.exit(3)").await;
    assert!(out.starts_with("3.") && code == Some(3), "{out}");

    let mandelbrot = r#"
import numpy as np
from PIL import Image
y, x = np.mgrid[-1.2:1.2:480j, -2.2:0.9:640j]
c = x + 1j * y
z = np.zeros_like(c)
steps = np.zeros(c.shape)
for step in range(60):
    inside = np.abs(z) < 2
    z[inside] = z[inside] ** 2 + c[inside]
    steps[inside] = step
Image.fromarray((steps * 4).astype("uint8")).save("mandelbrot.png")
print("drawn", Image.open("mandelbrot.png").size)
"#;
    let (out, code) = run(&python, folder.path(), &["numpy", "PIL"], mandelbrot).await;
    assert!(out.contains("drawn (640, 480)") && code == Some(0), "{out}");
    assert!(folder.path().join("mandelbrot.png").exists());

    let chart = r#"
import os, subprocess, sys, tempfile
import matplotlib.pyplot as plt
plt.plot([1, 3, 2]); plt.title("Größe"); plt.savefig("chart.png")
tempfile.TemporaryFile().write(b"x")
print(subprocess.run([sys.executable, "-c", "print('child')"], capture_output=True, text=True).stdout)
print(os.getcwd(), sorted(os.listdir()))
"#;
    for _ in 0..2 {
        let (out, code) = run(&python, folder.path(), &["matplotlib"], chart).await;
        assert!(out.contains("child") && out.contains("chart.png") && code == Some(0), "{out}");
    }

    let nosy = r#"
import pathlib, socket, urllib.request
for name, act in {
    "home": lambda: list(pathlib.Path(r"HOME").iterdir()),
    "internet": lambda: urllib.request.urlopen("https://pypi.org", timeout=5),
    "server": lambda: socket.create_connection(("1.1.1.1", 443), timeout=5),
}.items():
    try:
        act(); print("reached", name)
    except Exception as error:
        print("no", name, type(error).__name__)
"#;
    let home = std::env::home_dir().unwrap();
    let (out, _) = run(&python, folder.path(), &[], &nosy.replace("HOME", &home.to_string_lossy())).await;
    assert!(!out.contains("reached"), "{out}");

    let packages = ["surely-there-is-no-such-package-4711".to_owned()];
    let wrong = python.prepare(&packages, |_| ()).await.unwrap_err().to_string();
    println!("{wrong}");
    assert!(wrong.contains("4711"));
}
