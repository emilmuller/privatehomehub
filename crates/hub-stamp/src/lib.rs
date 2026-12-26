//! What Windows shows about a program: its icon, what it is called, and its version. For build scripts.

use std::{env, fs, path::Path};

/// Does nothing for other systems. `program` is the name of the file, and `icon` where the icon is, from the folder of
/// the crate.
pub fn stamp(program: &str, description: &str, icon: &str) {
    println!("cargo:rerun-if-changed={icon}");
    println!("cargo:rerun-if-env-changed=HOMEHUB_VERSION");
    let variable = |name: &str| env::var(name).ok().filter(|value| !value.is_empty());
    if env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    let folder = variable("CARGO_MANIFEST_DIR").expect("cargo says where the crate is");
    let out = variable("OUT_DIR").expect("cargo says where to build");
    let version = variable("HOMEHUB_VERSION").or_else(|| variable("CARGO_PKG_VERSION")).expect("a crate has a version");
    // Windows wants four numbers and has no place for anything else.
    let mut numbers = version.split(['.', '-', '+']).map(|part| part.parse::<u16>().unwrap_or(0));
    let numbers = std::array::from_fn::<_, 3, _>(|_| numbers.next().unwrap_or(0)).map(|part| part.to_string());
    let numbers = format!("{},0", numbers.join(","));
    let icon = Path::new(&folder).join(icon).display().to_string().replace('\\', "/");
    let script = format!(
        r#"#include <winver.h>

1 ICON "{icon}"

VS_VERSION_INFO VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEOS VOS_NT_WINDOWS32
FILETYPE VFT_APP
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904b0"
        BEGIN
            VALUE "FileDescription", "{description}"
            VALUE "ProductName", "Private Home Hub"
            VALUE "FileVersion", "{version}"
            VALUE "ProductVersion", "{version}"
            VALUE "OriginalFilename", "{program}.exe"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"#
    );
    let path = Path::new(&out).join(format!("{program}.rc"));
    fs::write(&path, script).expect("the folder to build in can be written");
    // Only this program, because a crate can have several.
    embed_resource::compile_for(&path, [program], embed_resource::NONE).manifest_optional().expect("the icon is valid");
}
