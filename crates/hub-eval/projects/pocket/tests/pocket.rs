//! Runs the program the way the parents do.

use std::{path::PathBuf, process::Command};

struct Pocket(PathBuf);

impl Pocket {
    fn new(name: &str) -> Self {
        let file = std::env::temp_dir().join(format!("pocket-{name}-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&file);
        Self(file)
    }

    fn says(&self, language: &str, words: &str) -> String {
        let mut program = Command::new(env!("CARGO_BIN_EXE_pocket"));
        program.args(words.split(' ')).env("POCKET_FILE", &self.0).env("POCKET_LANGUAGE", language);
        let output = program.output().unwrap();
        String::from_utf8([output.stdout, output.stderr].concat()).unwrap()
    }
}

#[test]
fn money_comes_and_goes() {
    let pocket = Pocket::new("goes");
    assert_eq!(pocket.says("en", "pay Leo 50"), "Leo got 50.00 kr and now has 50.00 kr.\n");
    assert_eq!(pocket.says("no", "spend Leo 19,90"), "Leo brukte 19,90 kr og har 30,10 kr igjen.\n");
    assert_eq!(pocket.says("en", "spend Leo 40"), "Leo only has 30.10 kr.\n");
}

#[test]
fn children_are_in_the_order_of_the_alphabet() {
    let pocket = Pocket::new("order");
    pocket.says("en", "pay Leo 1");
    pocket.says("en", "pay Emma 2");
    assert_eq!(pocket.says("en", "show"), "Emma has 2.00 kr.\nLeo has 1.00 kr.\n");
}
