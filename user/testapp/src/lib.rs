//! The text of the test program: what the file had, with what was typed in
//! front of it.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

use core::ops::Range;

use user_app::edit::{Clipboard, Kind, Outcome, TextField};

/// Longest text; more is refused. It is more than a copy may have, so that the
/// lanes can try one that is too long.
pub const NOTES_CAP: usize = 6 * 1024;

pub struct Notes {
    text: TextField<NOTES_CAP>,
    /// How many bytes at the end are still the file's; the ones before were
    /// typed or pasted.
    rest: usize,
    /// How long the file is, as far as it is known.
    stored: usize,
    /// The file is not all here, so saving would lose the rest.
    incomplete: bool,
}

impl Default for Notes {
    fn default() -> Self {
        Notes {
            text: TextField::new(Kind::Document),
            rest: 0,
            stored: 0,
            incomplete: false,
        }
    }
}

impl Notes {
    /// Add a piece of the file at the end. What does not fit is left out, and
    /// the text is then incomplete.
    pub fn load(&mut self, piece: &[u8]) {
        let count = self.text.append(piece);
        self.rest += count;
        self.stored = self.bytes().len();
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
        self.stored = if saved { self.bytes().len() } else { 0 };
    }

    /// Type a byte at the caret, which begins in front of the file's text;
    /// false when full.
    pub fn insert(&mut self, byte: u8) -> bool {
        let inserted = self.text.insert(&[byte]);
        self.count_rest();
        inserted
    }

    /// A key of the editor: it types, selects, copies, cuts or pastes.
    pub fn key(&mut self, key: i64, clipboard: &mut impl Clipboard) -> Outcome {
        let outcome = self.text.key(key, clipboard);
        let changed = match outcome {
            Outcome::Edited => true,
            Outcome::Said(notice) => notice.changed(),
            _ => false,
        };
        if changed {
            self.count_rest();
        }
        outcome
    }

    /// After a change, which ends at the caret: only what is behind it can still
    /// be the file's.
    fn count_rest(&mut self) {
        self.rest = self.rest.min(self.bytes().len() - self.text.caret());
    }

    /// Take out everything typed. False, and nothing changes, when saving the
    /// rest would not make the file shorter.
    pub fn shorten(&mut self) -> bool {
        if self.rest >= self.stored {
            return false;
        }
        self.text.remove_front(self.bytes().len() - self.rest);
        true
    }

    pub fn bytes(&self) -> &[u8] {
        self.text.bytes()
    }

    pub fn first_line(&self) -> &str {
        let line = self.bytes().split(|byte| *byte == b'\n').next();
        core::str::from_utf8(line.unwrap_or(&[])).unwrap_or("?")
    }

    /// The selected bytes.
    pub fn selection(&self) -> Range<usize> {
        self.text.selection()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use user_app::edit::Notice;
    use userlib as sys;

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
    fn what_one_program_copies_the_other_pastes_and_can_drop_again() {
        let mut shared = Shared(Vec::new());
        let mut one = Notes::default();
        one.load(b"one\nmore\n");
        let select = [sys::KEY_SELECT_END, sys::KEY_CTRL_C];
        for key in select {
            one.key(key, &mut shared);
        }
        assert_eq!((one.selection(), &shared.0[..]), (0..3, &b"one"[..]));

        let mut other = Notes::default();
        other.load(b"file");
        assert!(other.insert(b'<'));
        let said = other.key(sys::KEY_CTRL_V, &mut shared);
        assert_eq!(said, Outcome::Said(Notice::Pasted { bytes: 3, lines: 1 }));
        assert_eq!(other.bytes(), b"<onefile");
        // Pasted text is typed text.
        other.set_saved(true);
        assert!(other.shorten());
        assert_eq!(other.bytes(), b"file");
    }

    /// What was cut from the file's own text is not in the rest any more.
    #[test]
    fn a_cut_in_the_files_text_leaves_less_of_it() {
        let mut shared = Shared(Vec::new());
        let mut notes = Notes::default();
        notes.load(b"abcdef");
        assert!(notes.insert(b'x'));
        for key in [
            sys::KEY_SELECT_RIGHT,
            sys::KEY_SELECT_RIGHT,
            sys::KEY_CTRL_X,
        ] {
            notes.key(key, &mut shared);
        }
        assert_eq!((notes.bytes(), &shared.0[..]), (&b"xcdef"[..], &b"ab"[..]));
        notes.set_saved(true);
        assert!(notes.shorten());
        assert_eq!(notes.bytes(), b"cdef");
    }

    /// As a person or a lane gets there: copy everything and paste it behind.
    #[test]
    fn the_text_can_grow_past_what_a_copy_may_have() {
        let mut shared = Shared(Vec::new());
        let mut notes = Notes::default();
        notes.load(b"reemplazo user editor\n");
        let mut said = Outcome::Ignored;
        for _ in 0..8 {
            notes.key(sys::KEY_CTRL_A, &mut shared);
            said = notes.key(sys::KEY_CTRL_C, &mut shared);
            // The first paste replaces the selection by the same.
            notes.key(sys::KEY_CTRL_V, &mut shared);
            notes.key(sys::KEY_CTRL_V, &mut shared);
        }
        assert_eq!(said, Outcome::Said(Notice::Copied(2816)));
        notes.key(sys::KEY_CTRL_A, &mut shared);
        said = notes.key(sys::KEY_CTRL_C, &mut shared);
        assert_eq!(said, Outcome::Said(Notice::TooLong(5632)));
        assert_eq!(shared.0.len(), 2816);
    }
}
