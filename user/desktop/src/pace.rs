//! Two limits the binary keeps: how long the programs wait for their turn, and
//! how many surfaces the menu may use.

use user_gpui::tab_strip::MAX_ROWS;

/// The longest the programs wait while input keeps arriving.
const TURN_MS: i64 = 15;

/// When to let the programs run. The event service gives the processor to
/// nobody, so the shell has to.
#[derive(Default)]
pub struct Turns {
    last: i64,
}

impl Turns {
    /// Whether to yield at `now`, the time since boot (negative when there is
    /// no clock). Without input, always.
    pub fn due(&mut self, now: i64, input: bool) -> bool {
        let due = !input || now < 0 || now.saturating_sub(self.last) >= TURN_MS;
        if due {
            self.last = now;
        }
        due
    }
}

/// How many surfaces of an exact size the menu gets.
const EXACT_SURFACES: usize = 16;

/// The surface of the menu. A window is as large as its surface, and the kernel
/// never gives a process the addresses of an unmapped surface again. So the
/// menu keeps its surface while the number of rows is the same, and once it has
/// changed too often, takes one for [`MAX_ROWS`] and keeps that one for good.
#[derive(Default)]
pub struct MenuSurface {
    rows: Option<usize>,
    made: usize,
}

impl MenuSurface {
    /// The rows of the surface to make for a menu of `rows`; `None` to use the
    /// one there is.
    pub fn replace(&mut self, rows: usize) -> Option<usize> {
        if self.rows == Some(rows) || (self.rows == Some(MAX_ROWS) && self.made > EXACT_SURFACES) {
            return None;
        }
        self.made += 1;
        let rows = if self.made > EXACT_SURFACES {
            MAX_ROWS
        } else {
            rows
        };
        self.rows = Some(rows);
        self.rows
    }

    /// There is no surface any more.
    pub fn lost(&mut self) {
        self.rows = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use user_gpui::tab_strip::{Layout, Menu};

    #[test]
    fn programs_get_a_turn_while_input_keeps_arriving() {
        let mut turns = Turns::default();
        assert!(turns.due(1_000, false));
        let given: Vec<i64> = (1_001..1_100).filter(|now| turns.due(*now, true)).collect();
        assert_eq!(given, [1_015, 1_030, 1_045, 1_060, 1_075, 1_090]);
        assert!(turns.due(1_091, false));
        assert!(turns.due(-1, true) && turns.due(-1, true));
    }

    fn pages(rows: usize) -> usize {
        let size = Menu::new(1280, &Layout::new(1280, 0, None), rows)
            .frame
            .size;
        (size.width.0 as usize * size.height.0 as usize * 4).div_ceil(4096)
    }

    #[test]
    fn opening_the_menu_again_makes_no_surface() {
        let mut surface = MenuSurface::default();
        assert_eq!(surface.replace(3), Some(3));
        assert!((0..10_000).all(|_| surface.replace(3).is_none()));
        assert_eq!(surface.replace(4), Some(4));
        surface.lost();
        assert_eq!(surface.replace(4), Some(4));
    }

    /// Whatever the number of programs does, everything fits the addresses the
    /// kernel has for one process: 4096 pages, 1000 of them the desktop's.
    #[test]
    fn a_menu_that_keeps_changing_stays_within_the_address_space() {
        let mut surface = MenuSurface::default();
        let mut used = 1000;
        for turn in 0..10_000 {
            if let Some(rows) = surface.replace(MAX_ROWS - turn % 2) {
                assert!(1000 + pages(rows) <= 1000 + 128);
                used += pages(rows);
            }
        }
        assert!(used <= 4096, "{used}");
        assert_eq!(surface.replace(1), None, "the largest one holds any menu");
    }
}
