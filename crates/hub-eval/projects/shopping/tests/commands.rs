//! Runs the program the way people do.

use std::{path::PathBuf, process::Command};

struct Shopping(PathBuf);

impl Shopping {
    fn new(name: &str) -> Self {
        let file = std::env::temp_dir().join(format!("shopping-{name}-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&file);
        Self(file)
    }

    fn says(&self, words: &str) -> String {
        let mut program = Command::new(env!("CARGO_BIN_EXE_shopping"));
        let output = program.args(words.split(' ')).env("SHOPPING_LIST", &self.0).output().unwrap();
        String::from_utf8([output.stdout, output.stderr].concat()).unwrap()
    }
}

#[test]
fn things_are_added_and_ticked_off() {
    let shopping = Shopping::new("ticked");
    assert_eq!(shopping.says("add milk 2 --shop Kiwi"), "2 × milk is on the list.\n");
    assert_eq!(shopping.says("add bread"), "Bread is on the list.\n");
    assert_eq!(shopping.says("bought milk"), "Milk is ticked off.\n");
    assert_eq!(shopping.says("show"), "[x] 2 × milk (Kiwi)\n[ ] Bread\n");
}

#[test]
fn unknown_commands_show_what_there_is() {
    assert!(Shopping::new("unknown").says("fly").contains("add <thing>"));
}
