//! Text built in a fixed buffer, for `write!` without an allocator.

/// At most `N` bytes of UTF-8. What does not fit is left out, never half a
/// character.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Text<const N: usize> {
    bytes: [u8; N],
    len: usize,
}

impl<const N: usize> Text<N> {
    pub const fn new() -> Self {
        Text {
            bytes: [0; N],
            len: 0,
        }
    }

    /// The text of one `format_args!`.
    pub fn of(arguments: core::fmt::Arguments<'_>) -> Self {
        let mut text = Text::new();
        let _ = core::fmt::write(&mut text, arguments);
        text
    }

    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or("")
    }
}

impl<const N: usize> Default for Text<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> core::fmt::Write for Text<N> {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        for letter in text.chars() {
            let end = self.len + letter.len_utf8();
            let Some(room) = self.bytes.get_mut(self.len..end) else {
                return Err(core::fmt::Error);
            };
            letter.encode_utf8(room);
            self.len = end;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_does_not_fit_is_left_out_at_a_character() {
        assert_eq!(Text::<16>::of(format_args!("a{}ñ", 12)).as_str(), "a12ñ");
        assert_eq!(Text::<3>::of(format_args!("abñ")).as_str(), "ab");
        // Nothing after the cut, even if it would fit.
        assert_eq!(Text::<3>::of(format_args!("abñ{}", 1)).as_str(), "ab");
        assert_eq!(Text::<0>::of(format_args!("a")).as_str(), "");
    }
}
