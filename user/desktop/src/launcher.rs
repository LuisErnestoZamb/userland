//! In-tab application launcher. It is a modal cell overlay, never a floating
//! compositor window: the shell owns the bar and this menu, the active app is
//! restored byte-for-byte on the next ordinary render.

use userlib as sys;

use crate::util::{ATTR_INVERSE, ATTR_TEXT, ATTR_TITLE, Screen};

const FIRST_COL: usize = 8;
const LAST_COL: usize = 48;
const ENTRY_COL_FIRST: usize = 10;
const ENTRY_COL_LAST: usize = 42;
const ENTRY_ROWS: [usize; 4] = [5, 7, 9, 11];

pub fn entry_at_cell(col: usize, row: usize) -> Option<usize> {
    if !(ENTRY_COL_FIRST..=ENTRY_COL_LAST).contains(&col) {
        return None;
    }
    ENTRY_ROWS.iter().position(|candidate| *candidate == row)
}

pub fn render(screen: &Screen, active: usize, closed: &[bool; 4]) {
    for row in 3..=13 {
        for col in FIRST_COL..=LAST_COL {
            let attr = if row == 3 || row == 13 {
                ATTR_TITLE
            } else {
                ATTR_TEXT
            };
            screen.cell(col as u16, row, b' ', attr);
        }
    }
    screen.text(FIRST_COL as u16, 3, b" reemplazo launcher", ATTR_TITLE);
    let names = [
        b"1  drivers",
        b"2  chat".as_slice(),
        b"3  editor",
        b"4  terminal",
    ];
    for (index, name) in names.iter().enumerate() {
        let row = ENTRY_ROWS[index] as u16;
        let attr = if index == active {
            ATTR_INVERSE
        } else {
            ATTR_TITLE
        };
        for col in ENTRY_COL_FIRST..=ENTRY_COL_LAST {
            screen.cell(col as u16, row, b' ', attr);
        }
        let mut x = screen.text(ENTRY_COL_FIRST as u16 + 1, row, name, attr);
        let state: &[u8] = if closed[index] {
            b"  (closed)"
        } else {
            b"  (open)"
        };
        x = screen.text(x, row, state, attr);
        let _ = x;
    }
    screen.text(
        FIRST_COL as u16,
        13,
        b" Enter/open  Up/Down/select  Esc/close ",
        ATTR_TITLE,
    );
}

pub fn activate(index: usize, active: &mut usize, closed: &mut [bool; 4]) -> Option<usize> {
    if index >= closed.len() {
        return None;
    }
    *active = index;
    closed[index] = false;
    Some(index)
}

/// Consume one key while the menu is modal. `Some(index)` requests activation;
/// `None` means the key was consumed without leaving the menu. Escape is the
/// only key that reports `Some(usize::MAX)` (close without activating).
pub fn key(key: i64, selection: &mut usize) -> Option<usize> {
    match key {
        sys::KEY_ESC => Some(usize::MAX),
        sys::KEY_UP | sys::KEY_LEFT => {
            *selection = selection.saturating_sub(1);
            None
        }
        sys::KEY_DOWN | sys::KEY_RIGHT | sys::KEY_TAB => {
            *selection = (*selection + 1).min(2);
            None
        }
        sys::KEY_HOME => {
            *selection = 0;
            None
        }
        sys::KEY_END => {
            *selection = 2;
            None
        }
        sys::KEY_ENTER => Some(*selection),
        k if k == b'1' as i64 => Some(0),
        k if k == b'2' as i64 => Some(1),
        k if k == b'3' as i64 => Some(2),
        _ => None,
    }
}
