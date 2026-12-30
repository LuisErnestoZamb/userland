//! How long the programs wait for their turn, and when the menu needs another
//! surface.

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

/// The surface of the menu. A window is as large as its surface, so the menu keeps
/// its surface while the number of rows is the same, and has another one when that
/// changes.
#[derive(Default)]
pub struct MenuSurface {
    rows: Option<usize>,
}

impl MenuSurface {
    /// The rows of the surface to make for a menu of `rows`; `None` to use the
    /// one there is.
    pub fn replace(&mut self, rows: usize) -> Option<usize> {
        if self.rows == Some(rows) {
            return None;
        }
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

    #[test]
    fn programs_get_a_turn_while_input_keeps_arriving() {
        let mut turns = Turns::default();
        assert!(turns.due(1_000, false));
        let given: Vec<i64> = (1_001..1_100).filter(|now| turns.due(*now, true)).collect();
        assert_eq!(given, [1_015, 1_030, 1_045, 1_060, 1_075, 1_090]);
        assert!(turns.due(1_091, false));
        assert!(turns.due(-1, true) && turns.due(-1, true));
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

    /// The kernel uses the addresses of a surface again, so there may be any number.
    #[test]
    fn a_menu_that_keeps_changing_always_has_its_own_size() {
        let mut surface = MenuSurface::default();
        for turn in 0..10_000 {
            let rows = 3 + turn % 2;
            assert_eq!(surface.replace(rows), Some(rows));
        }
    }
}
