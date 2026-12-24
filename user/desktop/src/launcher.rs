//! The keys of the menu the plus opens. It is modal: while it is open, no key
//! goes to a program.

use userlib as sys;

/// What a key does with the menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Choice {
    /// Select this row, or go on with the same one.
    Select(usize),
    /// Open the program in this row.
    Open(usize),
    Close,
}

/// The row a digit names: `1` is the first.
pub fn digit_row(key: i64) -> Option<usize> {
    let first = i64::from(b'1');
    (first..=i64::from(b'9'))
        .contains(&key)
        .then(|| (key - first) as usize)
}

/// One key with row `selected` of `count` marked.
pub fn key(key: i64, selected: usize, count: usize) -> Choice {
    let last = count.saturating_sub(1);
    match key {
        sys::KEY_ESC => Choice::Close,
        sys::KEY_UP | sys::KEY_LEFT => Choice::Select(selected.saturating_sub(1)),
        sys::KEY_DOWN | sys::KEY_RIGHT | sys::KEY_TAB => Choice::Select((selected + 1).min(last)),
        sys::KEY_HOME => Choice::Select(0),
        sys::KEY_END => Choice::Select(last),
        sys::KEY_ENTER if selected < count => Choice::Open(selected),
        _ => match digit_row(key) {
            Some(row) if row < count => Choice::Open(row),
            _ => Choice::Select(selected),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_selection_stays_inside_the_list() {
        assert_eq!(key(sys::KEY_DOWN, 0, 3), Choice::Select(1));
        assert_eq!(key(sys::KEY_TAB, 2, 3), Choice::Select(2));
        assert_eq!(key(sys::KEY_UP, 0, 3), Choice::Select(0));
        assert_eq!(key(sys::KEY_END, 0, 3), Choice::Select(2));
        assert_eq!(key(sys::KEY_HOME, 2, 3), Choice::Select(0));
        assert_eq!(key(sys::KEY_ESC, 2, 3), Choice::Close);
        assert_eq!(key(b'x'.into(), 2, 3), Choice::Select(2));
    }

    #[test]
    fn only_rows_that_exist_open() {
        assert_eq!(key(sys::KEY_ENTER, 1, 3), Choice::Open(1));
        assert_eq!(key(b'3'.into(), 0, 3), Choice::Open(2));
        assert_eq!(key(b'4'.into(), 0, 3), Choice::Select(0));
        assert_eq!(key(b'0'.into(), 0, 3), Choice::Select(0));
        for any in [sys::KEY_ENTER, sys::KEY_DOWN, sys::KEY_END, b'1'.into()] {
            assert_eq!(key(any, 0, 0), Choice::Select(0));
        }
    }
}
