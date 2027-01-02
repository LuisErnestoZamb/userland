use super::*;

/// The kernel's, with its limit and its answers.
#[derive(Default)]
pub(crate) struct Kernel {
    pub(crate) copied: Vec<u8>,
    pub(crate) sets: usize,
    pub(crate) broken: Option<i64>,
}

impl Clipboard for Kernel {
    fn set(&mut self, text: &[u8]) -> i64 {
        self.sets += 1;
        if let Some(errno) = self.broken {
            return errno;
        }
        if text.len() > 4096 {
            return sys::EINVAL;
        }
        self.copied = text.to_vec();
        0
    }

    fn get(&mut self, room: &mut [u8; sys::CLIP_CAP]) -> i64 {
        if let Some(errno) = self.broken {
            return errno;
        }
        room[..self.copied.len()].copy_from_slice(&self.copied);
        self.copied.len() as i64
    }
}

/// A program without a selection: the three keys take the text whole.
struct Whole(Vec<u8>, usize);

impl Editable for Whole {
    fn selected(&self) -> &[u8] {
        &self.0
    }

    fn replace(&mut self, text: &[u8]) -> bool {
        let fits = text.len() <= self.1;
        if fits {
            self.0 = text.to_vec();
        }
        fits
    }
}

#[test]
fn a_text_without_a_selection_is_copied_cut_and_pasted_whole() {
    let mut kernel = Kernel::default();
    let mut one = Whole(b"one\n".to_vec(), 8);
    let said = key(sys::KEY_CTRL_V, &mut one, &mut kernel);
    assert_eq!(said, Some(Notice::Empty));
    let said = key(sys::KEY_CTRL_C, &mut one, &mut kernel);
    assert_eq!((said, &one.0[..]), (Some(Notice::Copied(4)), &b"one\n"[..]));
    let said = key(sys::KEY_CTRL_X, &mut one, &mut kernel);
    assert_eq!((said, &one.0[..]), (Some(Notice::Cut(4)), &b""[..]));
    for letter in [sys::KEY_CTRL_C, sys::KEY_CTRL_X] {
        let said = key(letter, &mut one, &mut kernel);
        assert_eq!(said, Some(Notice::NothingSelected));
    }

    // Another program gets it, as often as it wants.
    let mut other = Whole(b"other".to_vec(), 8);
    for _ in 0..2 {
        let said = key(sys::KEY_CTRL_V, &mut other, &mut kernel);
        assert_eq!(said, Some(Notice::Pasted { bytes: 4, lines: 1 }));
        assert_eq!(other.0, b"one\n");
    }
}

#[test]
fn what_is_refused_changes_neither_the_text_nor_the_clipboard() {
    let mut kernel = Kernel {
        copied: b"kept".to_vec(),
        ..Kernel::default()
    };
    let mut text = Whole(vec![b'a'; sys::CLIP_CAP + 1], 3);
    for letter in [sys::KEY_CTRL_C, sys::KEY_CTRL_X] {
        let said = key(letter, &mut text, &mut kernel);
        assert_eq!(said, Some(Notice::TooLong(sys::CLIP_CAP + 1)));
    }
    let said = key(sys::KEY_CTRL_V, &mut text, &mut kernel);
    assert_eq!(said, Some(Notice::NoRoom(4)));
    assert_eq!((kernel.sets, &kernel.copied[..]), (0, &b"kept"[..]));
    kernel.copied = b"\x1b[2".to_vec();
    let said = key(sys::KEY_CTRL_V, &mut text, &mut kernel);
    assert_eq!(said, Some(Notice::NotText));
    assert_eq!(text.0.len(), sys::CLIP_CAP + 1);

    let mut text = Whole(b"abc".to_vec(), 3);
    kernel.broken = Some(sys::EFAULT);
    for letter in [sys::KEY_CTRL_C, sys::KEY_CTRL_X, sys::KEY_CTRL_V] {
        let said = key(letter, &mut text, &mut kernel);
        assert_eq!(said, Some(Notice::Failed(sys::EFAULT)));
    }
    assert_eq!(text.0, b"abc");
}

#[test]
fn every_other_key_is_the_programs() {
    let mut kernel = Kernel::default();
    let mut text = Whole(b"abc".to_vec(), 3);
    let mine = [sys::KEY_CTRL_C, sys::KEY_CTRL_X, sys::KEY_CTRL_V];
    for other in (0..=sys::KEY_SELECT_PGDN).filter(|other| !mine.contains(other)) {
        assert_eq!(key(other, &mut text, &mut kernel), None, "{other:#x}");
    }
    assert_eq!((&text.0[..], kernel.sets), (&b"abc"[..], 0));
}
