//! Where things stand in a view, so that a frame that somebody draws around them and the arrow keys find them.

use super::habits::View;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    pub columns: usize,
    /// Of one cell.
    pub width: f32,
    pub height: f32,
    /// Between cells, and under every row.
    pub gap: f32,
    /// Left and right of all of them.
    pub edge: f32,
}

impl Grid {
    pub fn new(view: View, room: f32) -> Self {
        let (least, height, gap, edge) = match view {
            View::Huge => (232., 262., 8., 16.),
            View::Large => (140., 156., 8., 16.),
            View::Small => (230., 52., 4., 12.),
            View::Details => return Self { columns: 1, width: (room - 16.).max(0.), height: 30., gap: 0., edge: 8. },
        };
        let inner = (room - 2. * edge).max(least);
        let columns = ((inner + gap) / (least + gap)).floor().max(1.);
        Self { columns: columns as usize, width: (inner - gap * (columns - 1.)) / columns, height, gap, edge }
    }

    pub fn row_height(&self) -> f32 {
        self.height + self.gap
    }

    /// Everything that a frame between two corners touches, of `count` things.
    pub fn touched(&self, a: (f32, f32), b: (f32, f32), count: usize) -> Vec<usize> {
        let along = |from: f32, to: f32, start: f32, size: f32, gap: f32, most: usize| {
            let (from, to) = (from.min(to) - start, from.max(to) - start);
            let first = ((from + gap) / (size + gap)).floor().max(0.) as usize;
            // Ending in the gap before something does not touch it.
            let end = (to / (size + gap)).floor() + 1.;
            first..(end.max(0.) as usize).min(most)
        };
        let columns = along(a.0, b.0, self.edge, self.width, self.gap, self.columns);
        let rows = along(a.1, b.1, 0., self.height, self.gap, count.div_ceil(self.columns));
        let cells = rows.flat_map(|row| columns.clone().map(move |column| row * self.columns + column));
        cells.filter(|cell| *cell < count).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_touches_what_it_crosses() {
        let grid = Grid { columns: 3, width: 100., height: 50., gap: 10., edge: 20. };
        assert_eq!(grid.touched((30., 10.), (31., 11.), 7), [0]);
        assert_eq!(grid.touched((240., 70.), (125., 10.), 7), [1, 2, 4, 5]);
        // In the gaps there is nothing.
        assert!(grid.touched((121., 51.), (129., 59.), 7).is_empty());
        assert!(grid.touched((0., 0.), (19., 500.), 7).is_empty());
        assert_eq!(grid.touched((0., -40.), (900., 900.), 7).len(), 7);
    }

    #[test]
    fn cells_fill_the_room() {
        let grid = Grid::new(View::Large, 1000.);
        assert_eq!(grid.columns, 6);
        assert!((2. * grid.edge + 6. * grid.width + 5. * grid.gap - 1000.).abs() < 0.01);
        assert_eq!(Grid::new(View::Huge, 100.).columns, 1);
    }
}
