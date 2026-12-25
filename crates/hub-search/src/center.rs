//! Takes away what everything has in common for a model.
//!
//! A model puts all questions of a home into about the same corner of its space, and all texts into another one. How far
//! apart these corners are says nothing about a question or a text, and short texts lie closest to the middle of
//! theirs, so they would seem to fit a little to every question. Counted from the middle, texts that have nothing to do
//! with a question are about 0 away for every model, and what fits stands out more.

use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use crate::{Model, Result, SearchError};

/// A question, and the text that answers it and none of the others.
#[derive(Deserialize)]
pub struct Pair {
    pub question: String,
    pub text: String,
}

/// Questions and texts of a family that nobody has. They are some of those that the search is measured with
/// (`hub-eval/lookups`), and do as well as all of them.
pub static PAIRS: LazyLock<Vec<Pair>> =
    LazyLock::new(|| serde_json::from_str(include_str!("pairs.json")).expect("the file is part of the program"));

/// Where the middle of all questions is for a model, and the middle of all texts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Center {
    #[serde(with = "in_letters")]
    questions: Vec<f32>,
    #[serde(with = "in_letters")]
    texts: Vec<f32>,
}

impl Center {
    /// From what a model made of the [`PAIRS`]. `None` if it does not know what belongs together.
    pub fn of(questions: &[Vec<f32>], texts: &[Vec<f32>]) -> Option<Self> {
        let center = Self { questions: middle(questions)?, texts: middle(texts)? };
        if center.questions.len() != center.texts.len() {
            return None;
        }
        let from_middle = |vectors: &[Vec<f32>], middle: &[f32]| -> Vec<Vec<f32>> {
            vectors.iter().map(|vector| without(vector, middle)).collect()
        };
        let questions = from_middle(questions, &center.questions);
        let texts = from_middle(texts, &center.texts);
        let is_first = |(question, right): (&Vec<f32>, &Vec<f32>)| {
            let fits = product(question, right);
            fits > 0.0 && texts.iter().all(|text| std::ptr::eq(text, right) || product(question, text) < fits)
        };
        let right = questions.iter().zip(&texts).filter(|pair| is_first(*pair)).count();
        (right * 2 > questions.len()).then_some(center)
    }

    /// Lets the model read the [`PAIRS`].
    pub fn find(model: &dyn Model) -> Result<Option<Self>> {
        let questions: Vec<&str> = PAIRS.iter().map(|pair| pair.question.as_str()).collect();
        let texts: Vec<&str> = PAIRS.iter().map(|pair| pair.text.as_str()).collect();
        Ok(Self::of(&model.read(&questions, true)?, &model.read(&texts, false)?))
    }
}

/// A model that counts from the middle. The shelves need one, see [`Model::read`].
pub struct Centered<M> {
    model: M,
    center: Center,
    name: String,
}

impl<M: Model> Centered<M> {
    pub fn new(model: M, center: Center) -> Self {
        // What the model says itself cannot be compared with this.
        let name = format!("{}/centered", model.name());
        Self { model, center, name }
    }
}

impl<M: Model> Model for Centered<M> {
    fn name(&self) -> &str {
        &self.name
    }

    fn read(&self, texts: &[&str], is_question: bool) -> Result<Vec<Vec<f32>>> {
        let middle = if is_question { &self.center.questions } else { &self.center.texts };
        let read = self.model.read(texts, is_question)?;
        if read.iter().any(|vector| vector.len() != middle.len()) {
            return Err(SearchError::Model(format!("{} is not the model that it was", self.model.name())));
        }
        Ok(read.iter().map(|vector| without(vector, middle)).collect())
    }

    fn get_ready(&self) {
        self.model.get_ready();
    }
}

fn product(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// As long as all others. One that points nowhere stays as it is.
fn even(mut vector: Vec<f32>) -> Vec<f32> {
    let length = product(&vector, &vector).sqrt();
    // What is left of a model that says the same about everything is only rounding.
    if length > 1e-4 {
        vector.iter_mut().for_each(|number| *number /= length);
    } else {
        vector.fill(0.0);
    }
    vector
}

/// Not quite all of the way there: so few texts also have something in common by chance, and the more they differ, the
/// more of it is that.
fn middle(vectors: &[Vec<f32>]) -> Option<Vec<f32>> {
    let count = vectors.len() as f32;
    let mut middle = vec![0.0; vectors.first()?.len()];
    for vector in vectors {
        middle.iter_mut().zip(even(vector.clone())).for_each(|(sum, number)| *sum += number / count);
    }
    let common = product(&middle, &middle);
    let by_chance = (1.0 - common) / (count - 1.0);
    let sure = if common > by_chance { 1.0 - by_chance / common } else { 0.0 };
    middle.iter_mut().for_each(|number| *number *= sure);
    Some(middle)
}

fn without(vector: &[f32], middle: &[f32]) -> Vec<f32> {
    let vector = even(vector.to_vec());
    even(vector.iter().zip(middle).map(|(number, middle)| number - middle).collect())
}

/// Thousands of numbers, in one line of a file.
mod in_letters {
    use data_encoding::BASE64;
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(numbers: &[f32], to: S) -> Result<S::Ok, S::Error> {
        let bytes: Vec<u8> = numbers.iter().flat_map(|number| number.to_le_bytes()).collect();
        to.serialize_str(&BASE64.encode(&bytes))
    }

    pub fn deserialize<'a, D: Deserializer<'a>>(from: D) -> Result<Vec<f32>, D::Error> {
        let bytes = BASE64.decode(String::deserialize(from)?.as_bytes()).map_err(D::Error::custom)?;
        Ok(bytes.as_chunks().0.iter().map(|four| f32::from_le_bytes(*four)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything points far to one side, and a little to where it belongs.
    fn leaning(place: usize, side: usize) -> Vec<f32> {
        (0..30)
            .map(|n| {
                if n == side {
                    1.0
                } else if n == place {
                    0.4
                } else {
                    0.0
                }
            })
            .collect()
    }

    #[test]
    fn what_all_have_in_common_does_not_count() {
        let questions: Vec<Vec<f32>> = (0..24).map(|n| leaning(n, 28)).collect();
        let texts: Vec<Vec<f32>> = (0..24).map(|n| leaning(n, 29)).collect();
        let center = Center::of(&questions, &texts).unwrap();
        let close = |question: usize, text: usize| {
            product(&without(&questions[question], &center.questions), &without(&texts[text], &center.texts))
        };
        assert!(product(&even(questions[1].clone()), &even(texts[1].clone())) < 0.2);
        let kept: Center = serde_json::from_str(&serde_json::to_string(&center).unwrap()).unwrap();
        assert_eq!(kept, center);
        assert!(close(1, 1) > 0.6 && close(1, 2).abs() < 0.1, "{} {}", close(1, 1), close(1, 2));
    }

    #[test]
    fn a_model_has_to_know_what_belongs_together() {
        // One that says the same about everything, and one that puts the wrong things together.
        assert_eq!(Center::of(&vec![vec![1.0; 30]; 24], &vec![vec![1.0; 30]; 24]), None);
        let questions: Vec<Vec<f32>> = (0..24).map(|n| leaning(n, 28)).collect();
        let wrong: Vec<Vec<f32>> = (0..24).map(|n| leaning((n + 1) % 24, 29)).collect();
        assert_eq!(Center::of(&questions, &wrong), None);
    }
}
