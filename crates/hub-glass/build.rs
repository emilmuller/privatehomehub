//! Compiles the shaders for Direct3D, with the compiler of the Windows SDK as gpui does.

use std::{env, fs, path::Path};

/// What each part of the shaders is for.
const SHADERS: [(&str, &[(&str, &str)]); 2] = [
    (
        "src/glass.hlsl",
        &[
            ("whole", "vs_4_1"),
            ("first_half", "ps_4_1"),
            ("next_half", "ps_4_1"),
            ("glass_corner", "vs_4_1"),
            ("glass", "ps_4_1"),
        ],
    ),
    ("src/spark/spark.hlsl", &[("spark_corner", "vs_4_1"), ("spark_light", "ps_4_1")]),
];

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    for (file, _) in SHADERS {
        println!("cargo::rerun-if-changed={file}");
    }
    println!("cargo::rerun-if-env-changed=GPUI_FXC_PATH");
    if env::var("CARGO_CFG_TARGET_OS").is_ok_and(|system| system == "windows") {
        let folder = env::var("OUT_DIR").expect("cargo names a folder");
        for (file, parts) in SHADERS {
            for (name, model) in parts {
                compile(file, name, model, &Path::new(&folder).join(format!("{name}.cso")));
            }
        }
    }
}

#[cfg(windows)]
fn compile(file: &str, name: &str, model: &str, to: &Path) {
    use std::process::Command;

    let compiler = env::var_os("GPUI_FXC_PATH").map(Into::into).filter(|path: &std::path::PathBuf| path.exists());
    let compiler = compiler.unwrap_or_else(|| {
        let processor = env::var("CARGO_CFG_TARGET_ARCH").expect("cargo names the processor");
        let sdk = find_msvc_tools::find_windows_sdk(&processor).expect("the Windows SDK is installed");
        let mut places = sdk.path().map(|folder| folder.join("fxc.exe"));
        places.find(|path| path.is_file()).expect("the Windows SDK has fxc.exe, or GPUI_FXC_PATH says where it is")
    });
    let mut command = Command::new(compiler);
    command.args(["/nologo", "/O3", "/T", model, "/E", name, "/Fo"]).arg(to).arg(file);
    let said = command.output().expect("fxc.exe runs");
    if !said.status.success() {
        println!("cargo::error=the shader {name} does not compile: {}", String::from_utf8_lossy(&said.stderr));
    }
    assert!(fs::exists(to).unwrap_or_default() || !said.status.success(), "fxc.exe writes {}", to.display());
}

/// There is no such compiler on other systems. An empty file is enough to check whether the rest compiles.
#[cfg(not(windows))]
fn compile(_: &str, _: &str, _: &str, to: &Path) {
    assert!(
        env::var_os("CARGO_CFG_DEBUG_ASSERTIONS").is_some(),
        "a release for Windows has to be built on Windows, where the compiler for the shaders is"
    );
    fs::write(to, []).expect("the folder of cargo can be written");
}
