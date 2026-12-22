/// The meaning of a picture or a text. Only its direction matters, so a byte for each number is precise enough and
/// keeps a hundred thousand photos below 80 MB.
#[derive(Clone, PartialEq, Eq)]
pub struct Vector(Box<[i8]>);

impl Vector {
    pub fn new(numbers: &[f32]) -> Self {
        let largest = numbers.iter().fold(f32::MIN_POSITIVE, |largest, number| largest.max(number.abs()));
        Self(numbers.iter().map(|number| (number / largest * 127.0).round() as i8).collect())
    }

    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self(bytes.iter().map(|byte| byte.cast_signed()).collect())
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        self.0.iter().map(|number| number.cast_unsigned()).collect()
    }

    /// 1 for the same direction, 0 for nothing in common. Vectors of different kinds have nothing in common.
    pub fn similarity(&self, other: &Self) -> f32 {
        if self.0.len() != other.0.len() {
            return 0.0;
        }
        let product =
            |a: &Self, b: &Self| -> i32 { a.0.iter().zip(&b.0).map(|(a, b)| i32::from(*a) * i32::from(*b)).sum() };
        let lengths = (product(self, self) as f32 * product(other, other) as f32).sqrt();
        if lengths == 0.0 { 0.0 } else { product(self, other) as f32 / lengths }
    }
}
