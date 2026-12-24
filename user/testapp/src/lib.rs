//! The text of the test program: what the file had, with what was typed in
//! front of it.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

/// Longest text; more is refused.
pub const NOTES_CAP: usize = 4096;

pub struct Notes {
    bytes: [u8; NOTES_CAP],
    len: usize,
    /// How many bytes at the front were typed.
    typed: usize,
    /// How long the file is, as far as it is known.
    stored: usize,
    /// The file is not all here, so saving would lose the rest.
    incomplete: bool,
}

impl Default for Notes {
    fn default() -> Self {
        Notes {
            bytes: [0; NOTES_CAP],
            len: 0,
            typed: 0,
            stored: 0,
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
        self.stored = self.len;
        self.incomplete |= count < piece.len();
    }

    /// The file could not be read to its end.
    pub fn set_incomplete(&mut self) {
        self.incomplete = true;
    }

    pub fn is_incomplete(&self) -> bool {
        self.incomplete
    }

    /// The file has this text now, or something unknown after a failed save.
    pub fn set_saved(&mut self, saved: bool) {
        self.stored = if saved { self.len } else { 0 };
    }

    /// Insert a typed byte after the ones typed before; false when full.
    pub fn insert(&mut self, byte: u8) -> bool {
        if self.len == NOTES_CAP {
            return false;
        }
        self.bytes.copy_within(self.typed..self.len, self.typed + 1);
        self.bytes[self.typed] = byte;
        self.typed += 1;
        self.len += 1;
        true
    }

    /// Take out everything typed. False, and nothing changes, when saving the
    /// rest would not make the file shorter.
    pub fn shorten(&mut self) -> bool {
        if self.len - self.typed >= self.stored {
            return false;
        }
        self.bytes.copy_within(self.typed..self.len, 0);
        self.len -= self.typed;
        self.typed = 0;
        true
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    pub fn first_line(&self) -> &str {
        let line = self.bytes().split(|byte| *byte == b'\n').next();
        core::str::from_utf8(line.unwrap_or(&[])).unwrap_or("?")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_text_goes_in_front_in_the_order_of_the_keys() {
        let mut notes = Notes::default();
        notes.load(b"reemplazo ");
        notes.load(b"user editor\nmore\n");
        for byte in *b"ab1 " {
            assert!(notes.insert(byte));
        }
        assert_eq!(notes.bytes(), b"ab1 reemplazo user editor\nmore\n");
        assert_eq!(notes.first_line(), "ab1 reemplazo user editor");
        notes.set_saved(true);
        assert!(notes.shorten());
        assert_eq!(notes.bytes(), b"reemplazo user editor\nmore\n");
        assert!(notes.insert(b'z'));
        assert_eq!(notes.first_line(), "zreemplazo user editor");
    }

    /// A shorter save proves something only if the file has the typed text.
    #[test]
    fn only_a_longer_file_can_be_shortened() {
        let mut notes = Notes::default();
        notes.load(b"file");
        assert!(!notes.shorten(), "nothing typed");
        assert!(notes.insert(b'a'));
        assert!(!notes.shorten(), "typed and not saved");
        assert_eq!(notes.bytes(), b"afile");
        notes.set_saved(true);
        assert!(notes.insert(b'b') && notes.shorten());
        assert_eq!(notes.bytes(), b"file");
        notes.set_saved(true);
        assert!(!notes.shorten(), "already short");
        assert!(notes.insert(b'c'));
        notes.set_saved(false);
        assert!(!notes.shorten(), "the file is unknown");
    }

    #[test]
    fn a_file_that_is_not_all_here_is_incomplete() {
        let mut notes = Notes::default();
        notes.load(&[b'x'; NOTES_CAP]);
        assert!(!notes.is_incomplete());
        notes.load(b"y");
        assert!(notes.is_incomplete());
        let mut notes = Notes::default();
        notes.set_incomplete();
        assert!(notes.is_incomplete());
    }

    #[test]
    fn a_full_text_takes_no_more() {
        let mut notes = Notes::default();
        notes.load(&[b'x'; NOTES_CAP - 1]);
        assert!(notes.insert(b'a') && !notes.insert(b'b'));
        assert_eq!(notes.bytes().len(), NOTES_CAP);
        notes.load(b"more");
        assert_eq!((notes.bytes()[0], notes.bytes().len()), (b'a', NOTES_CAP));
    }
}
