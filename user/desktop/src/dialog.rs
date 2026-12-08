//! Bounded controls for in-tab modal dialogs. No allocation, floating window
//! or toolkit dependency: the app owns the overlay and every path byte.
// Transient: the editor dialogs consume this module in the next increment.
#![allow(dead_code)]

use userlib as sys;

use crate::util::{ATTR_INVERSE, ATTR_TITLE, Screen};

pub const PATH_CAP: usize = 256;

pub struct PathInput {
    bytes: [u8; PATH_CAP],
    len: usize,
    cursor: usize,
}

impl PathInput {
    pub const fn new() -> Self {
        Self {
            bytes: [b' '; PATH_CAP],
            len: 0,
            cursor: 0,
        }
    }

    pub fn set(&mut self, value: &[u8]) -> bool {
        if value.len() > PATH_CAP {
            return false;
        }
        self.bytes[..value.len()].copy_from_slice(value);
        self.len = value.len();
        self.cursor = value.len();
        true
    }

    pub fn clear(&mut self) {
        self.len = 0;
        self.cursor = 0;
    }

    pub fn value(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    pub fn copy_value(&self, out: &mut [u8; PATH_CAP]) -> Option<usize> {
        if self.len > out.len() {
            return None;
        }
        out[..self.len].copy_from_slice(self.value());
        Some(self.len)
    }

    pub fn key(&mut self, key: i64) -> bool {
        match key {
            sys::KEY_LEFT => self.cursor = self.cursor.saturating_sub(1),
            sys::KEY_RIGHT => self.cursor = (self.cursor + 1).min(self.len),
            sys::KEY_HOME => self.cursor = 0,
            sys::KEY_END => self.cursor = self.len,
            sys::KEY_BACKSPACE => {
                if self.cursor == 0 {
                    return false;
                }
                let at = self.cursor - 1;
                self.bytes.copy_within(self.cursor..self.len, at);
                self.len -= 1;
                self.cursor = at;
            }
            sys::KEY_DELETE => {
                if self.cursor >= self.len {
                    return false;
                }
                self.bytes
                    .copy_within(self.cursor + 1..self.len, self.cursor);
                self.len -= 1;
            }
            0x15 => self.clear(), // Ctrl+U: replace the whole path conveniently.
            0x21..=0x7e => {
                if self.len >= PATH_CAP || key == b'\\' as i64 {
                    return false;
                }
                let at = self.cursor;
                self.bytes.copy_within(at..self.len, at + 1);
                self.bytes[at] = key as u8;
                self.len += 1;
                self.cursor += 1;
            }
            _ => return false,
        }
        true
    }

    pub fn render(&self, screen: &Screen, y: u16) {
        screen.row(y, ATTR_INVERSE);
        screen.text(5, y, b"path> ", ATTR_INVERSE);
        let available = (screen.cols as usize).saturating_sub(12).max(1);
        let start = self.cursor.saturating_sub(available);
        let end = self.len.min(start + available);
        screen.text(11, y, &self.bytes[start..end], ATTR_INVERSE);
        let cursor_x = 11 + (self.cursor - start) as u16;
        if cursor_x < screen.cols {
            let glyph = if self.cursor < end {
                self.bytes[self.cursor]
            } else {
                b' '
            };
            screen.cell(cursor_x, y, glyph, ATTR_TITLE);
        }
    }
}
