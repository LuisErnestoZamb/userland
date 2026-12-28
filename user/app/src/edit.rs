//! Text that a person edits, selects, copies and pastes with the keyboard. All
//! programs with text use this one, so that the keys are the same everywhere.
//!
//! | Key | What it does |
//! |---|---|
//! | Shift and an arrow, Home, End, PgUp or PgDn | selects from the caret |
//! | Ctrl+A | selects everything |
//! | Ctrl+C, Ctrl+X, Ctrl+V | copies, cuts, pastes |
//! | Esc | drops the selection |
//!
//! The clipboard is the kernel's, one for all programs. A copy, a cut or a paste
//! is done whole or not at all, and a [`Notice`] says why not.
//!
//! **Pasting never sends anything.** In a [`Kind::Prompt`] only the Enter key of
//! the person is [`Outcome::Submit`]. A program that runs what it is given must
//! run it on that outcome alone, and paint all the lines of the text before:
//! what was pasted waits in it with its line feeds.

use core::fmt;
use core::ops::Range;

use user_gpui::{Canvas, Pixels, Point, Rgba, px, widgets};
use userlib as sys;

/// Lines that PgUp and PgDn go.
const PAGE: usize = 16;

/// Where copies go. A trait so that the tests need no kernel.
pub trait Clipboard {
    /// Replace what was copied: 0, or the errno and nothing changed.
    fn set(&mut self, text: &[u8]) -> i64;
    /// Read it: its length, or an errno.
    fn get(&mut self, room: &mut [u8; sys::CLIP_CAP]) -> i64;
}

/// The one that all programs share: system calls 74 and 75.
pub struct SystemClipboard;

impl Clipboard for SystemClipboard {
    fn set(&mut self, text: &[u8]) -> i64 {
        sys::clip_set(text)
    }

    fn get(&mut self, room: &mut [u8; sys::CLIP_CAP]) -> i64 {
        sys::clip_get(room)
    }
}

/// What a text is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// The Editor's: Enter is a new line.
    Document,
    /// The line of a chat or a terminal: Enter is [`Outcome::Submit`].
    Prompt,
    /// What a chat or a terminal has answered: it can only be copied.
    ReadOnly,
}

/// What a key did.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    /// Nothing; the key may mean something else to the program.
    Ignored,
    /// The caret or the selection moved.
    Moved,
    /// The text is another one.
    Edited,
    /// The person pressed Enter in a [`Kind::Prompt`].
    Submit,
    /// Something to show the person. [`Notice::changed`] says if the text did.
    Said(Notice),
}

/// The result of a copy, a cut or a paste, in the person's words.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Notice {
    Copied(usize),
    Cut(usize),
    Pasted {
        bytes: usize,
        lines: usize,
    },
    /// More than the clipboard holds; it keeps what it had.
    TooLong(usize),
    NothingSelected,
    /// Nothing was copied yet.
    Empty,
    /// No room for so many bytes; the text is as it was.
    NoRoom(usize),
    /// What was copied has letters that nobody would see, or is not UTF-8.
    NotText,
    ReadOnly,
    /// The kernel refused.
    Failed(i64),
}

impl Notice {
    /// Is the text another one now?
    pub fn changed(self) -> bool {
        matches!(self, Notice::Cut(_) | Notice::Pasted { .. })
    }
}

impl fmt::Display for Notice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Notice::Copied(bytes) => write!(f, "Copiado: {bytes} bytes."),
            Notice::Cut(bytes) => write!(f, "Cortado: {bytes} bytes."),
            Notice::Pasted { bytes, lines: 1 } => write!(f, "Pegado: {bytes} bytes."),
            Notice::Pasted { bytes, lines } => {
                write!(f, "Pegado: {bytes} bytes en {lines} líneas.")
            }
            Notice::TooLong(bytes) => write!(
                f,
                "No se ha copiado nada: son {bytes} bytes y el límite es {}.",
                sys::CLIP_CAP
            ),
            Notice::NothingSelected => f.write_str("No hay nada seleccionado."),
            Notice::Empty => f.write_str("No hay nada copiado."),
            Notice::NoRoom(bytes) => write!(f, "No caben {bytes} bytes más."),
            Notice::NotText => f.write_str("No se ha pegado nada: lo copiado no es texto."),
            Notice::ReadOnly => f.write_str("Este texto no se puede cambiar."),
            Notice::Failed(errno) => write!(f, "El portapapeles ha fallado (errno={errno})."),
        }
    }
}

/// Is this a key that only a [`TextField`] understands? A program with keys of
/// its own can give the field these and keep the plain arrows.
pub fn is_selection_key(key: i64) -> bool {
    matches!(
        key,
        sys::KEY_SELECT_UP
            ..=sys::KEY_SELECT_PGDN
                | sys::KEY_CTRL_A
                | sys::KEY_CTRL_C
                | sys::KEY_CTRL_V
                | sys::KEY_CTRL_X
    )
}

/// A letter without a picture of its own, or one that turns the order of the
/// others around: what is on the screen would not be what is in the text.
fn is_hidden(letter: char) -> bool {
    let shown = matches!(letter, '\n' | '\t');
    (letter.is_control() && !shown)
        || matches!(letter, '\u{AD}' | '\u{FEFF}')
        || matches!(letter, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}')
}

/// Text that a paste may bring: the person can see all of it.
fn is_text(bytes: &[u8]) -> bool {
    core::str::from_utf8(bytes).is_ok_and(|text| !text.chars().any(is_hidden))
}

/// At most `N` bytes with a caret, and a selection from the caret to an anchor.
pub struct TextField<const N: usize> {
    kind: Kind,
    bytes: [u8; N],
    len: usize,
    caret: usize,
    /// The other end of the selection.
    anchor: Option<usize>,
}

impl<const N: usize> TextField<N> {
    pub const fn new(kind: Kind) -> Self {
        TextField {
            kind,
            bytes: [0; N],
            len: 0,
            caret: 0,
            anchor: None,
        }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    /// The selected bytes; an empty range at the caret when there are none.
    pub fn selection(&self) -> Range<usize> {
        let anchor = self.anchor.unwrap_or(self.caret);
        anchor.min(self.caret)..anchor.max(self.caret)
    }

    /// The program's own text at the end, whatever the kind. The caret stays.
    /// How many bytes fitted.
    pub fn append(&mut self, text: &[u8]) -> usize {
        let count = text.len().min(N - self.len);
        self.bytes[self.len..self.len + count].copy_from_slice(&text[..count]);
        self.len += count;
        count
    }

    /// Take out the first `count` bytes. The caret stays at its letter, and the
    /// selection goes.
    pub fn remove_front(&mut self, count: usize) {
        let count = count.min(self.len);
        self.bytes.copy_within(count..self.len, 0);
        self.len -= count;
        self.caret = self.caret.saturating_sub(count);
        self.anchor = None;
    }

    pub fn clear(&mut self) {
        self.remove_front(self.len);
    }

    /// Put `text` at the caret, in place of the selection. False, and nothing
    /// changes, when it does not fit.
    pub fn insert(&mut self, text: &[u8]) -> bool {
        let Range { start, end } = self.selection();
        if text.len() > N - (self.len - (end - start)) {
            return false;
        }
        self.bytes.copy_within(end..self.len, start + text.len());
        self.bytes[start..start + text.len()].copy_from_slice(text);
        self.len = self.len - (end - start) + text.len();
        self.caret = start + text.len();
        self.anchor = None;
        true
    }

    /// One key code of `userlib`.
    pub fn key(&mut self, key: i64, clipboard: &mut impl Clipboard) -> Outcome {
        if (sys::KEY_SELECT_UP..=sys::KEY_SELECT_PGDN).contains(&key) {
            // The same key without Shift.
            let to = self.target(key - sys::KEY_SELECT_UP + sys::KEY_UP);
            let anchor = self.anchor.unwrap_or(self.caret);
            self.caret = to;
            self.anchor = (anchor != to).then_some(anchor);
            return Outcome::Moved;
        }
        match key {
            sys::KEY_UP..=sys::KEY_PGDN => {
                let selected = self.selection();
                self.caret = match key {
                    // Out of the selection at that side.
                    sys::KEY_LEFT if !selected.is_empty() => selected.start,
                    sys::KEY_RIGHT if !selected.is_empty() => selected.end,
                    _ => self.target(key),
                };
                self.anchor = None;
                Outcome::Moved
            }
            sys::KEY_ESC if self.anchor.is_some() => {
                self.anchor = None;
                Outcome::Moved
            }
            sys::KEY_CTRL_A => {
                self.caret = self.len;
                self.anchor = (self.len > 0).then_some(0);
                Outcome::Moved
            }
            sys::KEY_CTRL_C => match self.copy(clipboard) {
                Ok(bytes) => Outcome::Said(Notice::Copied(bytes)),
                Err(notice) => Outcome::Said(notice),
            },
            sys::KEY_CTRL_X => Outcome::Said(self.cut(clipboard)),
            sys::KEY_CTRL_V => Outcome::Said(self.paste(clipboard)),
            sys::KEY_ENTER if self.kind == Kind::Prompt => Outcome::Submit,
            sys::KEY_ENTER => self.typed(b'\n'),
            sys::KEY_TAB => self.typed(b'\t'),
            sys::KEY_BACKSPACE => self.erase(sys::KEY_LEFT),
            sys::KEY_DELETE => self.erase(sys::KEY_RIGHT),
            0x20..=0x7E => self.typed(key as u8),
            _ => Outcome::Ignored,
        }
    }

    fn typed(&mut self, byte: u8) -> Outcome {
        if self.kind == Kind::ReadOnly {
            Outcome::Ignored
        } else if self.insert(&[byte]) {
            Outcome::Edited
        } else {
            Outcome::Said(Notice::NoRoom(1))
        }
    }

    /// Take out the selection, or the letter in that direction.
    fn erase(&mut self, towards: i64) -> Outcome {
        if self.kind == Kind::ReadOnly {
            return Outcome::Ignored;
        }
        if self.anchor.is_none() {
            let to = self.target(towards);
            if to == self.caret {
                return Outcome::Ignored;
            }
            self.anchor = Some(to);
        }
        self.insert(&[]);
        Outcome::Edited
    }

    fn copy(&self, clipboard: &mut impl Clipboard) -> Result<usize, Notice> {
        let selected = &self.bytes()[self.selection()];
        if selected.is_empty() {
            return Err(Notice::NothingSelected);
        }
        if selected.len() > sys::CLIP_CAP {
            return Err(Notice::TooLong(selected.len()));
        }
        match clipboard.set(selected) {
            0 => Ok(selected.len()),
            errno => Err(Notice::Failed(errno)),
        }
    }

    fn cut(&mut self, clipboard: &mut impl Clipboard) -> Notice {
        if self.kind == Kind::ReadOnly {
            return Notice::ReadOnly;
        }
        // Only what was copied leaves the text.
        match self.copy(clipboard) {
            Ok(bytes) => {
                self.insert(&[]);
                Notice::Cut(bytes)
            }
            Err(notice) => notice,
        }
    }

    fn paste(&mut self, clipboard: &mut impl Clipboard) -> Notice {
        if self.kind == Kind::ReadOnly {
            return Notice::ReadOnly;
        }
        let mut room = [0; sys::CLIP_CAP];
        let count = clipboard.get(&mut room);
        let Some(text) = usize::try_from(count).ok().and_then(|len| room.get(..len)) else {
            return Notice::Failed(count);
        };
        if text.is_empty() {
            Notice::Empty
        } else if !is_text(text) {
            Notice::NotText
        } else if !self.insert(text) {
            Notice::NoRoom(text.len())
        } else {
            let feeds = text.iter().filter(|byte| **byte == b'\n').count();
            // A line feed at the end begins no line, but in a prompt it is as
            // good as an Enter: it counts there.
            let lines = feeds + usize::from(self.kind == Kind::Prompt || !text.ends_with(b"\n"));
            Notice::Pasted {
                bytes: text.len(),
                lines,
            }
        }
    }

    /// Where the caret goes with this key, `KEY_UP` to `KEY_PGDN`.
    fn target(&self, key: i64) -> usize {
        match key {
            sys::KEY_LEFT => self.before(self.caret),
            sys::KEY_RIGHT => self.after(self.caret),
            sys::KEY_HOME => self.line_start(self.caret),
            sys::KEY_END => self.line_end(self.caret),
            sys::KEY_UP => self.lines_up(1),
            sys::KEY_PGUP => self.lines_up(PAGE),
            sys::KEY_DOWN => self.lines_down(1),
            sys::KEY_PGDN => self.lines_down(PAGE),
            _ => self.caret,
        }
    }

    /// Does a letter begin here? The other bytes of a UTF-8 letter do not.
    fn is_letter_start(&self, at: usize) -> bool {
        self.bytes()
            .get(at)
            .is_none_or(|byte| byte & 0b1100_0000 != 0b1000_0000)
    }

    fn before(&self, at: usize) -> usize {
        let starts = (0..at).rev().find(|at| self.is_letter_start(*at));
        starts.unwrap_or(0)
    }

    fn after(&self, at: usize) -> usize {
        let starts = (at + 1..self.len).find(|at| self.is_letter_start(*at));
        starts.unwrap_or(self.len)
    }

    fn line_start(&self, at: usize) -> usize {
        let feed = self.bytes[..at].iter().rposition(|byte| *byte == b'\n');
        feed.map_or(0, |feed| feed + 1)
    }

    fn line_end(&self, at: usize) -> usize {
        let feed = self.bytes()[at..].iter().position(|byte| *byte == b'\n');
        feed.map_or(self.len, |feed| at + feed)
    }

    /// As many letters into the line at `start` as the caret is into its own.
    fn same_column(&self, start: usize) -> usize {
        let letters = (self.line_start(self.caret)..self.caret)
            .filter(|at| self.is_letter_start(*at))
            .count();
        let end = self.line_end(start);
        (0..letters).fold(start, |at, _| self.after(at).min(end))
    }

    /// From the first line, to its beginning.
    fn lines_up(&self, count: usize) -> usize {
        let mut start = self.line_start(self.caret);
        for _ in 0..count {
            if start == 0 {
                return 0;
            }
            start = self.line_start(start - 1);
        }
        self.same_column(start)
    }

    /// From the last line, to its end.
    fn lines_down(&self, count: usize) -> usize {
        let mut start = self.line_start(self.caret);
        for _ in 0..count {
            let end = self.line_end(start);
            if end == self.len {
                return self.len;
            }
            start = end + 1;
        }
        self.same_column(start)
    }
}

/// Paint one line of text with the part `selected` marked. The range is of bytes
/// of the line; what lies outside of it is left out.
pub fn paint_line(
    canvas: &mut Canvas<'_>,
    at: Point<Pixels>,
    line: &str,
    selected: Range<usize>,
    ground: Rgba,
    size: u8,
) {
    let start = selected.start.min(line.len());
    let end = selected.end.clamp(start, line.len());
    let parts = match (line.get(..start), line.get(start..end), line.get(end..)) {
        (Some(before), Some(marked), Some(after)) if start < end => {
            [(before, ground), (marked, widgets::ACCENT), (after, ground)]
        }
        _ => [(line, ground), ("", ground), ("", ground)],
    };
    let mut x = at.x.0;
    for (part, ground) in parts {
        if !part.is_empty() {
            let at = Point { x: px(x), y: at.y };
            x += canvas.draw_text_sized(at, part, widgets::TEXT, ground, size) as i32;
        }
    }
}

#[cfg(test)]
mod tests;
