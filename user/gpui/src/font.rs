//! Antialiased text, backed by `fontkit`'s bounded TrueType rasterizer.
//!
//! The DOS 8×8 bitmap this module used to carry *was* the look the operator
//! rejected ("muy fea, muy lejos a una interfaz moderna"). Ring-3 text now
//! parses the same compiled-in DejaVu Latin-1 subset the kernel chrome uses
//! and blends per-pixel coverage into the canvas: scalable, antialiased,
//! `no_std`, no allocator, and the same fail-closed crate caps.
//!
//! There is deliberately **no static glyph cache here**: the ring-3 canvas is
//! a host-testable library shared by several apps, and the desktop already
//! owns one cache-backed presenter static. A per-call `AaFont` keeps this
//! crate allocation-free and `.bss`-free (the desktop ELF gate refuses both).

use fontkit::{Font, FontError, GlyphBitmap};

/// One text run draws at most this many codepoints; a longer string is
/// clipped, never looped unboundedly.
pub const MAX_TEXT_CHARS: usize = 512;

/// The embedded font plus one 1.6 KB scratch bitmap. Constructed per text
/// call: parsing the 14 KB subset is a bounded table walk, and the scratch
/// never escapes the stack frame.
pub struct AaFont {
    font: Font<'static>,
    scratch: GlyphBitmap,
}

impl AaFont {
    /// Parse the compiled-in subset. `None` is a loud, fail-closed signal that
    /// the shipped bytes are broken — callers must fall back deliberately,
    /// never to invented glyph data.
    pub fn embedded() -> Option<Self> {
        let font = fontkit::embedded_font().ok()?;
        Some(Self {
            font,
            scratch: GlyphBitmap::empty(),
        })
    }

    /// Baseline-to-top distance at `px`.
    pub fn ascent(&self, px: u8) -> i32 {
        self.font.ascent_px(px)
    }

    /// Baseline-to-descender distance at `px`.
    pub fn descent(&self, px: u8) -> i32 {
        self.font.descent_px(px)
    }

    /// Rasterize one codepoint into the scratch bitmap. Control and missing
    /// codepoints resolve to the font's own `?` glyph (fontkit's rule).
    pub fn rasterize(&mut self, codepoint: char, px: u8) -> Result<&GlyphBitmap, FontError> {
        self.font.rasterize(codepoint, px, &mut self.scratch)?;
        Ok(&self.scratch)
    }

    /// Horizontal advance of one codepoint at `px`, rounded to whole pixels.
    pub fn advance(&self, codepoint: char, px: u8) -> i32 {
        (self.font.advance_q6(codepoint, px) >> 6).max(0)
    }

    /// Horizontal advance of a run at `px`, rounded to whole pixels.
    pub fn measure(&self, text: &str, px: u8) -> i32 {
        let mut total = 0i32;
        for codepoint in text.chars().take(MAX_TEXT_CHARS) {
            total = total.saturating_add(self.advance(codepoint, px));
        }
        total
    }
}
