use super::*;

use user_gpui::Size;
use user_gpui::text::BODY_PX;

/// The kernel's, with its limit and its answers.
#[derive(Default)]
struct Kernel {
    copied: Vec<u8>,
    sets: usize,
    broken: Option<i64>,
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

fn field<const N: usize>(kind: Kind, text: &[u8]) -> TextField<N> {
    let mut field = TextField::new(kind);
    assert_eq!(field.append(text), text.len());
    field
}

fn press<const N: usize>(field: &mut TextField<N>, keys: &[i64], kernel: &mut Kernel) -> Outcome {
    let press = |_, key: &i64| field.key(*key, kernel);
    keys.iter().fold(Outcome::Ignored, press)
}

#[test]
fn text_goes_from_a_document_to_every_other_program() {
    let mut kernel = Kernel::default();
    let mut document = field::<256>(Kind::Document, "uno\ndós\ntres".as_bytes());
    // The second line, without its line feed.
    let keys = [sys::KEY_DOWN, sys::KEY_SELECT_END, sys::KEY_CTRL_C];
    let said = press(&mut document, &keys, &mut kernel);
    assert_eq!(said, Outcome::Said(Notice::Copied(4)));
    assert_eq!(document.bytes(), "uno\ndós\ntres".as_bytes());

    let mut prompt = field::<64>(Kind::Prompt, b"<>");
    let said = press(&mut prompt, &[sys::KEY_RIGHT, sys::KEY_CTRL_V], &mut kernel);
    assert_eq!(said, Outcome::Said(Notice::Pasted { bytes: 4, lines: 1 }));
    assert_eq!(prompt.bytes(), "<dós>".as_bytes());
    // As often as wanted, and what is typed next goes after it.
    press(&mut prompt, &[sys::KEY_CTRL_V, b'!'.into()], &mut kernel);
    assert_eq!(prompt.bytes(), "<dósdós!>".as_bytes());

    // And back from a text that can only be read.
    let mut answer = field::<64>(Kind::ReadOnly, b"answer");
    press(
        &mut answer,
        &[sys::KEY_CTRL_A, sys::KEY_CTRL_C],
        &mut kernel,
    );
    press(
        &mut document,
        &[sys::KEY_CTRL_A, sys::KEY_CTRL_V],
        &mut kernel,
    );
    assert_eq!(document.bytes(), b"answer");
}

#[test]
fn a_cut_takes_out_what_it_copied() {
    let mut kernel = Kernel::default();
    let mut document = field::<64>(Kind::Document, b"abcdef");
    let right = sys::KEY_SELECT_RIGHT;
    let keys = [sys::KEY_RIGHT, right, right, sys::KEY_CTRL_X];
    let said = press(&mut document, &keys, &mut kernel);
    assert_eq!(said, Outcome::Said(Notice::Cut(2)));
    assert_eq!((document.bytes(), document.caret()), (&b"adef"[..], 1));
    assert_eq!(kernel.copied, b"bc");

    // Nothing leaves the text when the kernel did not take it.
    kernel.broken = Some(sys::EFAULT);
    let said = press(
        &mut document,
        &[sys::KEY_CTRL_A, sys::KEY_CTRL_X],
        &mut kernel,
    );
    assert_eq!(said, Outcome::Said(Notice::Failed(sys::EFAULT)));
    assert_eq!(document.bytes(), b"adef");
    let said = press(&mut document, &[sys::KEY_CTRL_V], &mut kernel);
    assert_eq!(said, Outcome::Said(Notice::Failed(sys::EFAULT)));
    assert_eq!(document.bytes(), b"adef");
}

#[test]
fn a_text_to_read_cannot_be_changed() {
    let mut kernel = Kernel {
        copied: b"x".to_vec(),
        ..Kernel::default()
    };
    let mut answer = field::<64>(Kind::ReadOnly, b"answer");
    for key in [sys::KEY_CTRL_X, sys::KEY_CTRL_V] {
        let said = press(&mut answer, &[sys::KEY_CTRL_A, key], &mut kernel);
        assert_eq!(said, Outcome::Said(Notice::ReadOnly));
    }
    for key in [
        b'a'.into(),
        sys::KEY_ENTER,
        sys::KEY_BACKSPACE,
        sys::KEY_DELETE,
    ] {
        assert_eq!(press(&mut answer, &[key], &mut kernel), Outcome::Ignored);
    }
    assert_eq!(
        (answer.bytes(), &kernel.copied[..]),
        (&b"answer"[..], &b"x"[..])
    );
}

#[test]
fn a_copy_of_the_limit_is_taken_and_one_byte_more_keeps_the_old_one() {
    let mut kernel = Kernel::default();
    let mut document = field::<5000>(Kind::Document, &[b'a'; 4096]);
    let all = [sys::KEY_CTRL_A, sys::KEY_CTRL_C];
    let said = press(&mut document, &all, &mut kernel);
    assert_eq!(said, Outcome::Said(Notice::Copied(4096)));
    assert_eq!(kernel.copied, [b'a'; 4096]);

    assert_eq!(document.append(b"b"), 1);
    for key in [sys::KEY_CTRL_C, sys::KEY_CTRL_X] {
        let said = press(&mut document, &[sys::KEY_CTRL_A, key], &mut kernel);
        assert_eq!(said, Outcome::Said(Notice::TooLong(4097)));
    }
    // The kernel was not even asked, and a refused cut deletes nothing.
    assert_eq!((kernel.sets, &kernel.copied[..]), (1, &[b'a'; 4096][..]));
    assert_eq!(document.bytes().len(), 4097);
    assert_eq!(
        Notice::TooLong(4097).to_string(),
        "No se ha copiado nada: son 4097 bytes y el límite es 4096."
    );
}

/// The rule for a terminal: only the person's Enter runs something, and by then
/// all the lines are in the text that it paints.
#[test]
fn pasted_lines_wait_for_the_enter_of_the_person() {
    let mut kernel = Kernel {
        copied: b"rm one\nrm two\n".to_vec(),
        ..Kernel::default()
    };
    let mut terminal = field::<64>(Kind::Prompt, b"");
    let said = press(&mut terminal, &[sys::KEY_CTRL_V], &mut kernel);
    // The last line feed begins a line that the person has to see too.
    let pasted = Notice::Pasted {
        bytes: 14,
        lines: 3,
    };
    assert_eq!(said, Outcome::Said(pasted));
    assert_eq!(pasted.to_string(), "Pegado: 14 bytes en 3 líneas.");
    assert_eq!(terminal.bytes(), b"rm one\nrm two\n");
    // Nor does any other key run it.
    for key in (0..=sys::KEY_SELECT_PGDN).filter(|key| *key != sys::KEY_ENTER) {
        let mut terminal = field::<64>(Kind::Prompt, b"rm one\nrm two\n");
        let outcome = terminal.key(key, &mut kernel);
        assert_ne!(outcome, Outcome::Submit, "key {key:#x}");
    }
    let outcome = press(&mut terminal, &[sys::KEY_ENTER], &mut kernel);
    assert_eq!(outcome, Outcome::Submit);
    assert_eq!(terminal.bytes(), b"rm one\nrm two\n");
    // In a document Enter is a line, and nothing is ever sent.
    let mut document = field::<64>(Kind::Document, b"");
    let outcome = press(&mut document, &[sys::KEY_ENTER], &mut kernel);
    assert_eq!((outcome, document.bytes()), (Outcome::Edited, &b"\n"[..]));
}

/// A carriage return or an escape would do something that nobody sees.
#[test]
fn only_text_that_can_be_seen_is_pasted() {
    let mut kernel = Kernel::default();
    let turned = "a\u{202e}b".as_bytes();
    for hidden in [
        &b"ls\rrm x"[..],
        b"\x1b[2J",
        b"a\0",
        b"\x7f",
        b"\xff\xfe",
        turned,
    ] {
        kernel.copied = hidden.to_vec();
        let mut terminal = field::<64>(Kind::Prompt, b"ok");
        let said = press(
            &mut terminal,
            &[sys::KEY_CTRL_A, sys::KEY_CTRL_V],
            &mut kernel,
        );
        assert_eq!(said, Outcome::Said(Notice::NotText), "{hidden:?}");
        assert_eq!(terminal.bytes(), b"ok");
    }
}

#[test]
fn a_paste_fits_whole_or_changes_nothing() {
    let mut kernel = Kernel::default();
    let mut prompt = field::<8>(Kind::Prompt, b"abcd");
    let said = press(&mut prompt, &[sys::KEY_CTRL_V], &mut kernel);
    assert_eq!(said, Outcome::Said(Notice::Empty));
    kernel.copied = b"12345".to_vec();
    let said = press(&mut prompt, &[sys::KEY_CTRL_V], &mut kernel);
    assert_eq!(said, Outcome::Said(Notice::NoRoom(5)));
    assert_eq!(prompt.bytes(), b"abcd");
    // The selection makes room.
    let keys = [sys::KEY_SELECT_RIGHT, sys::KEY_CTRL_V];
    let said = press(&mut prompt, &keys, &mut kernel);
    assert_eq!(said, Outcome::Said(Notice::Pasted { bytes: 5, lines: 1 }));
    assert_eq!(prompt.bytes(), b"12345bcd");
    let said = press(&mut prompt, &[b'x'.into()], &mut kernel);
    assert_eq!(said, Outcome::Said(Notice::NoRoom(1)));
}

#[test]
fn shift_selects_and_the_plain_key_lets_go() {
    let mut kernel = Kernel::default();
    let mut text = field::<64>(Kind::Document, "añb\nc\nlong".as_bytes());
    let mut after = |keys: &[i64]| {
        press(&mut text, keys, &mut kernel);
        (text.selection(), text.caret())
    };
    // ñ is one letter of two bytes.
    let right = sys::KEY_SELECT_RIGHT;
    assert_eq!(after(&[right, right]), (0..3, 3));
    assert_eq!(after(&[sys::KEY_SELECT_LEFT]), (0..1, 1));
    // Back at the anchor nothing is selected, and further it is the other way.
    assert_eq!(after(&[sys::KEY_SELECT_LEFT]), (0..0, 0));
    assert_eq!(after(&[sys::KEY_END, sys::KEY_SELECT_HOME]), (0..4, 0));
    assert_eq!(after(&[sys::KEY_RIGHT]), (4..4, 4));
    // The next line is shorter, and the end of the last one stops it.
    assert_eq!(after(&[sys::KEY_SELECT_DOWN]), (4..6, 6));
    assert_eq!(after(&[sys::KEY_SELECT_PGDN]), (4..11, 11));
    assert_eq!(after(&[sys::KEY_LEFT]), (4..4, 4));
    assert_eq!(after(&[sys::KEY_SELECT_PGUP]), (0..4, 0));
    assert_eq!(after(&[sys::KEY_ESC]), (0..0, 0));
    assert_eq!(after(&[sys::KEY_CTRL_A]), (0..11, 11));
    // The second line, which is shorter than the third.
    assert_eq!(after(&[sys::KEY_UP]), (6..6, 6));

    let said = press(&mut text, &[sys::KEY_CTRL_C], &mut kernel);
    assert_eq!(said, Outcome::Said(Notice::NothingSelected));
    assert_eq!(kernel.sets, 0);
    assert_eq!(
        press(&mut text, &[sys::KEY_ESC], &mut kernel),
        Outcome::Ignored
    );
}

#[test]
fn a_selection_is_typed_over_and_erased_whole() {
    let mut kernel = Kernel::default();
    let mut text = field::<64>(Kind::Document, "añb".as_bytes());
    let end = [sys::KEY_END, sys::KEY_BACKSPACE, sys::KEY_BACKSPACE];
    assert_eq!(press(&mut text, &end, &mut kernel), Outcome::Edited);
    assert_eq!(text.bytes(), b"a");
    press(&mut text, &[sys::KEY_CTRL_A, b'z'.into()], &mut kernel);
    assert_eq!(text.bytes(), b"z");
    let keys = [sys::KEY_CTRL_A, sys::KEY_DELETE];
    assert_eq!(press(&mut text, &keys, &mut kernel), Outcome::Edited);
    assert_eq!(text.bytes(), b"");
    for key in [sys::KEY_DELETE, sys::KEY_BACKSPACE] {
        assert_eq!(press(&mut text, &[key], &mut kernel), Outcome::Ignored);
    }
}

#[test]
fn the_selected_part_of_a_line_is_marked() {
    const WIDTH: usize = 120;
    let paint = |selected: Range<usize>| {
        let mut pixels = vec![0; WIDTH * 20];
        let size = Size {
            width: px(WIDTH as i32),
            height: px(20),
        };
        let at = Point { x: px(4), y: px(0) };
        let mut canvas = Canvas::new(&mut pixels, size);
        canvas.clear(widgets::SUNKEN);
        paint_line(
            &mut canvas,
            at,
            "añb cd",
            selected,
            widgets::SUNKEN,
            BODY_PX,
        );
        let before = 4 + canvas.measure_text_sized("a", BODY_PX) as usize;
        let marked = canvas.measure_text_sized("ñb", BODY_PX) as usize;
        (pixels, before..before + marked)
    };
    let (plain, _) = paint(2..2);
    let (marked, columns) = paint(1..4);
    let accent = widgets::ACCENT.to_rgb();
    assert!(!plain.contains(&accent));
    // The first row has no ink, only the ground.
    let first = |pixels: &[u32]| {
        (0..WIDTH)
            .filter(|x| pixels[*x] == accent)
            .collect::<Vec<_>>()
    };
    assert_eq!(first(&marked), columns.clone().collect::<Vec<_>>());
    // Every other letter stays where it was.
    for (at, (one, other)) in plain.iter().zip(&marked).enumerate() {
        assert!(columns.contains(&(at % WIDTH)) || one == other, "{at}");
    }
    // A range that is not of this line, or cuts a letter, marks nothing.
    assert_eq!(paint(50..90).0, plain);
    assert_eq!(paint(2..3).0, plain);
}
