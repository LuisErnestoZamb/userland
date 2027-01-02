//! The text of the test program: one of two fixed ones, or what was pasted.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

use user_app::clipboard::Editable;
use userlib as sys;

/// What a new file begins with and a save writes.
pub const LONG: &[u8] = b"reemplazo user editor\n";
/// The start of it: if a save left the old end in the file, it would be
/// [`LONG`] again.
pub const SHORT: &[u8] = b"reemplazo\n";

/// Longest text; the rest of a longer file is left out. Every copy fits.
pub const NOTES_CAP: usize = sys::CLIP_CAP;

/// What the program shows.
pub struct Notes {
    bytes: [u8; NOTES_CAP],
    len: usize,
    /// The file is not all here, so saving would lose the rest.
    incomplete: bool,
}

impl Default for Notes {
    fn default() -> Self {
        Notes {
            bytes: [0; NOTES_CAP],
            len: 0,
            incomplete: false,
        }
    }
}

impl Notes {
    /// Add a piece of the file at the end. What does not fit is left out, and
    /// the text is then incomplete.
    pub fn load(&mut self, piece: &[u8]) {
        let count = piece.len().min(NOTES_CAP - self.len);
        self.bytes[self.len..self.len + count].copy_from_slice(&piece[..count]);
        self.len += count;
        self.incomplete |= count < piece.len();
    }

    /// The file could not be read to its end.
    pub fn set_incomplete(&mut self) {
        self.incomplete = true;
    }

    pub fn is_incomplete(&self) -> bool {
        self.incomplete
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    pub fn first_line(&self) -> &str {
        let line = self.bytes().split(|byte| *byte == b'\n').next();
        core::str::from_utf8(line.unwrap_or(&[])).unwrap_or("?")
    }
}

/// There is no selection: the keys of the clipboard take the text whole.
impl Editable for Notes {
    fn selected(&self) -> &[u8] {
        self.bytes()
    }

    fn replace(&mut self, text: &[u8]) -> bool {
        let Some(place) = self.bytes.get_mut(..text.len()) else {
            return false;
        };
        place.copy_from_slice(text);
        self.len = text.len();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use user_app::clipboard::{self, Clipboard, Notice};

    #[test]
    fn a_file_comes_in_pieces_and_its_first_line_is_shown() {
        let mut notes = Notes::default();
        assert_eq!(notes.first_line(), "");
        notes.load(b"reemplazo ");
        notes.load(b"user editor\nmore\n");
        assert_eq!(notes.bytes(), b"reemplazo user editor\nmore\n");
        assert_eq!(notes.first_line(), "reemplazo user editor");
    }

    /// Else a save that does not cut the file would go unnoticed.
    #[test]
    fn the_short_text_is_shorter_and_has_another_first_line() {
        assert!(SHORT.len() < LONG.len());
        let line = |text| {
            let mut notes = Notes::default();
            notes.load(text);
            notes.first_line().to_string()
        };
        assert_ne!(line(SHORT), line(LONG));
    }

    #[test]
    fn a_file_that_is_not_all_here_is_incomplete() {
        let mut notes = Notes::default();
        notes.load(&[b'x'; NOTES_CAP]);
        assert!(!notes.is_incomplete());
        notes.load(b"y");
        assert!(notes.is_incomplete());
        assert_eq!(notes.bytes(), [b'x'; NOTES_CAP]);
        let mut notes = Notes::default();
        notes.set_incomplete();
        assert!(notes.is_incomplete());
        // And no paste makes it whole.
        assert!(notes.replace(LONG) && notes.is_incomplete());
    }

    /// The clipboard that two processes share.
    struct Shared(Vec<u8>);

    impl Clipboard for Shared {
        fn set(&mut self, text: &[u8]) -> i64 {
            self.0 = text.to_vec();
            0
        }

        fn get(&mut self, room: &mut [u8; sys::CLIP_CAP]) -> i64 {
            room[..self.0.len()].copy_from_slice(&self.0);
            self.0.len() as i64
        }
    }

    #[test]
    fn what_one_program_copies_the_other_pastes() {
        let mut shared = Shared(Vec::new());
        let mut one = Notes::default();
        one.load(LONG);
        let said = clipboard::key(sys::KEY_CTRL_C, &mut one, &mut shared);
        assert_eq!(said, Some(Notice::Copied(LONG.len())));
        assert_eq!((one.bytes(), &shared.0[..]), (LONG, LONG));

        let mut other = Notes::default();
        other.load(SHORT);
        let said = clipboard::key(sys::KEY_CTRL_V, &mut other, &mut shared);
        let bytes = LONG.len();
        assert_eq!(said, Some(Notice::Pasted { bytes, lines: 1 }));
        assert_eq!(other.bytes(), LONG);
    }

    #[test]
    fn a_cut_leaves_nothing_and_a_paste_brings_it_back() {
        let mut shared = Shared(Vec::new());
        let mut notes = Notes::default();
        notes.load(SHORT);
        let said = clipboard::key(sys::KEY_CTRL_X, &mut notes, &mut shared);
        assert_eq!(said, Some(Notice::Cut(SHORT.len())));
        assert_eq!((notes.bytes(), notes.first_line()), (&b""[..], ""));
        let said = clipboard::key(sys::KEY_CTRL_X, &mut notes, &mut shared);
        assert_eq!(said, Some(Notice::NothingSelected));
        clipboard::key(sys::KEY_CTRL_V, &mut notes, &mut shared);
        assert_eq!(notes.bytes(), SHORT);
    }

    #[test]
    fn the_longest_copy_fits() {
        let mut shared = Shared(vec![b'x'; sys::CLIP_CAP]);
        let mut notes = Notes::default();
        clipboard::key(sys::KEY_CTRL_V, &mut notes, &mut shared);
        assert_eq!(notes.bytes(), [b'x'; sys::CLIP_CAP]);
        assert!(!notes.replace(&[b'y'; NOTES_CAP + 1]));
        assert_eq!(notes.bytes(), [b'x'; sys::CLIP_CAP]);
    }
}
