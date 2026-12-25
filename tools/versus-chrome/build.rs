fn main() {
    println!("cargo::rerun-if-changed=src/av1.c");
    cc::Build::new().file("src/av1.c").opt_level(2).compile("av1");
    println!("cargo::rustc-link-lib=aom");
}
