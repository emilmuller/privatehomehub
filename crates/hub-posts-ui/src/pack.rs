//! Where the notes hang: in columns of the same width, and a long one takes two of them.

/// The column and the row of each, in the order in which they come. Each takes the first gap that it fits in, so the newest
/// ones are at the top and there are no holes between them.
pub fn pack(wide: impl IntoIterator<Item = bool>, columns: usize) -> Vec<(usize, usize)> {
    let columns = columns.max(1);
    let mut rows: Vec<Vec<bool>> = Vec::new();
    let place = |is_wide: bool| {
        let span = span(is_wide, columns);
        for row in 0.. {
            if row == rows.len() {
                rows.push(vec![false; columns]);
            }
            let free = (0..=columns - span).find(|column| !rows[row][*column..column + span].contains(&true));
            if let Some(column) = free {
                rows[row][column..column + span].fill(true);
                return (column, row);
            }
        }
        unreachable!("a new row has room for everything")
    };
    wide.into_iter().map(place).collect()
}

/// How many columns a note takes.
pub fn span(is_wide: bool, columns: usize) -> usize {
    if is_wide { columns.min(2) } else { 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_are_no_holes() {
        assert_eq!(pack([false, false, false, false], 3), [(0, 0), (1, 0), (2, 0), (0, 1)]);
        // The third one goes next to the wide one that did not fit any more.
        assert_eq!(pack([false, false, true, false], 3), [(0, 0), (1, 0), (0, 1), (2, 0)]);
        assert_eq!(pack([true, true, false], 3), [(0, 0), (0, 1), (2, 0)]);
        assert_eq!(pack([true, false, true], 1), [(0, 0), (0, 1), (0, 2)]);
        assert!(pack([], 3).is_empty());
    }
}
