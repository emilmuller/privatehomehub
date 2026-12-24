//! Compares with the numbers that the original models made of the same texts, which are in `hub-eval/lookups/vectors`.
//! `reference.py` in this folder says how to run it.

use std::{fs, path::Path};

use data_encoding::BASE64;
use hub_meaning::{Kind, Local, SMALL, STRONG};
use hub_search::Model;
use serde::Deserialize;

#[derive(Deserialize)]
struct Home {
    texts: Vec<Text>,
    questions: Vec<Question>,
}

#[derive(Deserialize)]
struct Text {
    title: String,
    text: String,
}

#[derive(Deserialize)]
struct Question {
    words: String,
}

#[derive(Deserialize)]
struct Vectors {
    texts: Vec<String>,
    questions: Vec<String>,
}

fn closeness(a: &[f32], b: &str) -> f32 {
    let b: Vec<f32> = BASE64.decode(b.as_bytes()).unwrap().iter().map(|byte| f32::from(byte.cast_signed())).collect();
    assert_eq!(a.len(), b.len());
    let product = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
    product(a, &b) / (product(a, a) * product(&b, &b)).sqrt()
}

async fn compare(kind: &'static Kind, original: &str, least: f32) {
    let folder = std::env::var("HUB_TEST_MEANING").unwrap();
    let lookups = Path::new(env!("CARGO_MANIFEST_DIR")).join("../hub-eval/lookups");
    let home: Home = serde_json::from_slice(&fs::read(lookups.join("practice.json")).unwrap()).unwrap();
    let vectors = fs::read(lookups.join(format!("vectors/{original}.practice.json"))).unwrap();
    let vectors: Vectors = serde_json::from_slice(&vectors).unwrap();
    let model = Local::open(kind, Path::new(&folder)).await.unwrap();

    let texts: Vec<String> =
        home.texts.iter().map(|Text { title, text }| format!("{}\n{}", title.trim(), text.trim())).collect();
    let texts: Vec<&str> = texts.iter().map(|text| text.trim()).collect();
    let questions: Vec<&str> = home.questions.iter().map(|question| question.words.as_str()).collect();
    for (texts, expected, is_question) in [(texts, vectors.texts, false), (questions, vectors.questions, true)] {
        let read = model.read(&texts, is_question).unwrap();
        assert_eq!(read.len(), expected.len());
        let mut all: Vec<f32> = read.iter().zip(&expected).map(|(read, expected)| closeness(read, expected)).collect();
        all.sort_by(f32::total_cmp);
        println!("{}: {} at least, {} in the middle", kind.name, all[0], all[all.len() / 2]);
        assert!(all[0] > least, "{}: {}", kind.name, all[0]);
    }
}

#[tokio::test]
#[ignore = "needs the model, which is large"]
async fn the_small_one_reads_like_the_original() {
    compare(&SMALL, "bekko-embedding-v1-a25m", 0.999).await;
}

/// This one is in whole numbers, which loses a little.
#[tokio::test]
#[ignore = "needs the model, which is large"]
async fn the_strong_one_reads_like_the_original() {
    compare(&STRONG, "bge-m3", 0.96).await;
}
