//! Copying, cutting and pasting, the same in every program.
//!
//! The clipboard is the kernel's, one for all programs. A copy, a cut or a paste
//! is done whole or not at all, and a [`Notice`] says why not. A program gives
//! its text as an [`Editable`] and its keys to [`key`].

use core::fmt;

use userlib as sys;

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

/// A text that is copied from and pasted into.
pub trait Editable {
    /// What a copy or a cut takes; empty when nothing is selected.
    fn selected(&self) -> &[u8];
    /// Put `text` in place of it. False, and nothing changes, when it does not
    /// fit.
    fn replace(&mut self, text: &[u8]) -> bool;
    /// It can only be copied.
    fn is_read_only(&self) -> bool {
        false
    }
    /// A line feed in it is as good as the Enter key of the person.
    fn is_prompt(&self) -> bool {
        false
    }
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

/// Ctrl+C, Ctrl+X or Ctrl+V, and what came of it. `None` for any other key.
pub fn key(key: i64, text: &mut impl Editable, clipboard: &mut impl Clipboard) -> Option<Notice> {
    Some(match key {
        sys::KEY_CTRL_C => match copy(text, clipboard) {
            Ok(bytes) => Notice::Copied(bytes),
            Err(notice) => notice,
        },
        sys::KEY_CTRL_X => cut(text, clipboard),
        sys::KEY_CTRL_V => paste(text, clipboard),
        _ => return None,
    })
}

fn copy(text: &impl Editable, clipboard: &mut impl Clipboard) -> Result<usize, Notice> {
    let selected = text.selected();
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

fn cut(text: &mut impl Editable, clipboard: &mut impl Clipboard) -> Notice {
    if text.is_read_only() {
        return Notice::ReadOnly;
    }
    // Only what was copied leaves the text.
    match copy(text, clipboard) {
        Ok(bytes) => {
            text.replace(&[]);
            Notice::Cut(bytes)
        }
        Err(notice) => notice,
    }
}

fn paste(text: &mut impl Editable, clipboard: &mut impl Clipboard) -> Notice {
    if text.is_read_only() {
        return Notice::ReadOnly;
    }
    let mut room = [0; sys::CLIP_CAP];
    let count = clipboard.get(&mut room);
    let Some(copied) = usize::try_from(count).ok().and_then(|len| room.get(..len)) else {
        return Notice::Failed(count);
    };
    if copied.is_empty() {
        Notice::Empty
    } else if !is_text(copied) {
        Notice::NotText
    } else if !text.replace(copied) {
        Notice::NoRoom(copied.len())
    } else {
        let feeds = copied.iter().filter(|byte| **byte == b'\n').count();
        // A line feed at the end begins no line, but in a prompt it is as
        // good as an Enter: it counts there.
        let lines = feeds + usize::from(text.is_prompt() || !copied.ends_with(b"\n"));
        Notice::Pasted {
            bytes: copied.len(),
            lines,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
