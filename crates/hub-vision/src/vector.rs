/// The meaning of a picture or a text. Only its direction matters, so a byte for each number is precise enough and
/// keeps a hundred thousand photos below 80 MB.
#[derive(Clone, PartialEq)]
pub struct Vector {
    numbers: Box<[i8]>,
    length: f32,
}

impl Vector {
    pub fn new(numbers: &[f32]) -> Self {
        let largest = numbers.iter().fold(f32::MIN_POSITIVE, |largest, number| largest.max(number.abs()));
        Self::of(numbers.iter().map(|number| (number / largest * 127.0).round() as i8).collect())
    }

    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self::of(bytes.iter().map(|byte| byte.cast_signed()).collect())
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        self.numbers.iter().map(|number| number.cast_unsigned()).collect()
    }

    fn of(numbers: Box<[i8]>) -> Self {
        let length = (product(&numbers, &numbers) as f32).sqrt();
        Self { numbers, length }
    }

    /// 1 for the same direction, 0 for nothing in common. Vectors of different kinds have nothing in common.
    pub fn similarity(&self, other: &Self) -> f32 {
        let lengths = self.length * other.length;
        if self.numbers.len() != other.numbers.len() || lengths == 0.0 {
            return 0.0;
        }
        product(&self.numbers, &other.numbers) as f32 / lengths
    }
}

fn product(a: &[i8], b: &[i8]) -> i32 {
    a.iter().zip(b).map(|(a, b)| i32::from(*a) * i32::from(*b)).sum()
}
