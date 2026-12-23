//! The studyriscv mark: four staggered rows that touch, one solid shape.
//!
//! The rows go from white to green, and are never all one color. The colors
//! move down a row each cycle, as instructions flow through the pipeline,
//! and the bottom one returns to the top.

use std::time::Duration;

/// Rows, top to bottom: (first column, columns).
const BARS: [(u16, u16); 4] = [(1, 5), (0, 7), (1, 6), (3, 3)];

/// Rows in the mark.
pub const ROWS: u16 = BARS.len() as u16;
/// The column where text beside the mark starts.
pub const TEXT_COLUMN: u16 = 12;

/// How long the colors rest on each row during the launch pass.
const PASS_STEP: Duration = Duration::from_millis(140);

/// The columns row `row` fills: (first, how many).
pub fn bar(row: u16) -> (u16, u16) {
    BARS[row as usize]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    /// One of the four logo colors, L0 to L3.
    Level(usize),
    /// An instruction is waiting.
    Yellow,
}

/// The color of each row at `cycle`. A finished program is at rest.
pub fn fills(cycle: u64, waiting: bool, done: bool) -> [Fill; 4] {
    let moved = if done { 0 } else { (cycle % 4) as usize };
    std::array::from_fn(|row| {
        let level = (row + 4 - moved) % 4;
        match level {
            3 if waiting => Fill::Yellow,
            _ => Fill::Level(level),
        }
    })
}

/// The colors `since` the launch: one pass down, then at rest.
pub fn launch(since: Duration) -> [Fill; 4] {
    fills(((since.as_millis() / PASS_STEP.as_millis()) as u64 + 1).min(4), false, false)
}

/// True while the launch pass is still moving.
pub fn launching(since: Duration) -> bool {
    since < PASS_STEP * 3
}

#[cfg(test)]
mod tests {
    use super::*;

    fn levels(row: [usize; 4]) -> [Fill; 4] {
        row.map(Fill::Level)
    }

    #[test]
    fn the_colors_move_down_a_row_each_cycle() {
        assert_eq!(fills(0, false, false), levels([0, 1, 2, 3]));
        assert_eq!(fills(1, false, false), levels([3, 0, 1, 2]));
        assert_eq!(fills(2, false, false), levels([2, 3, 0, 1]));
        assert_eq!(fills(4, false, false), fills(0, false, false));
        let waiting = fills(7, true, false);
        assert_eq!(waiting, [Fill::Level(1), Fill::Level(2), Fill::Yellow, Fill::Level(0)]);
        assert_eq!(fills(7, false, true), levels([0, 1, 2, 3]), "done is at rest");
    }

    #[test]
    fn the_launch_pass_goes_down_once_in_under_600_ms() {
        let green = |ms| launch(Duration::from_millis(ms)).iter().position(|f| *f == Fill::Level(3));
        assert_eq!([0, 140, 280, 420, 560].map(green), [0, 1, 2, 3, 3].map(Some));
        assert!(launching(Duration::from_millis(419)) && !launching(Duration::from_millis(420)));
        assert_eq!(launch(Duration::from_secs(60)), fills(0, false, false));
    }

    #[test]
    fn every_row_touches_the_next() {
        for pair in BARS.windows(2) {
            let [(a, n), (b, m)] = pair else { unreachable!() };
            assert!(a < &(b + m) && b < &(a + n));
        }
    }
}
