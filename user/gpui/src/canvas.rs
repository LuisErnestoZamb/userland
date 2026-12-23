//! Bounds-checked software rasterization over a mapped `0x00RRGGBB` surface.

use crate::color::Rgba;
use crate::font::{AaFont, MAX_TEXT_CHARS};
use crate::geometry::{Pixels, Point, Rect, Size};
use crate::text;

/// A bounded software canvas. Primitives clip to the declared extent and every
/// write is also checked against the backing slice.
pub struct Canvas<'a> {
    pixels: &'a mut [u32],
    size: Size<Pixels>,
}

impl<'a> Canvas<'a> {
    /// A non-positive extent makes an empty canvas. A longer backing slice is
    /// ignored outside the extent; a shorter one fails closed on each write.
    pub fn new(pixels: &'a mut [u32], size: Size<Pixels>) -> Self {
        Canvas { pixels, size }
    }

    pub fn size(&self) -> Size<Pixels> {
        self.size
    }

    fn width(&self) -> i32 {
        self.size.width.0.max(0)
    }

    fn height(&self) -> i32 {
        self.size.height.0.max(0)
    }

    fn clip_rect(&self) -> Rect<Pixels> {
        Rect {
            origin: Point {
                x: Pixels(0),
                y: Pixels(0),
            },
            size: Size {
                width: Pixels(self.width()),
                height: Pixels(self.height()),
            },
        }
    }

    /// Check only the backing allocation. Geometric clipping is deliberately
    /// separate so a test can prove that removing it paints outside the extent.
    fn slice_index(&self, x: i32, y: i32) -> Option<usize> {
        if x < 0 || y < 0 {
            return None;
        }
        let index = (y as usize)
            .checked_mul(self.width() as usize)?
            .checked_add(x as usize)?;
        (index < self.pixels.len()).then_some(index)
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        if x >= self.width() || y >= self.height() {
            return None;
        }
        self.slice_index(x, y)
    }

    pub fn clear(&mut self, color: Rgba) {
        self.fill_rect(self.clip_rect(), color);
    }

    pub fn fill_rect(&mut self, rect: Rect<Pixels>, color: Rgba) {
        let Some(clip) = rect.intersection(self.clip_rect()) else {
            return;
        };
        let word = color.to_rgb();
        for y in clip.origin.y.0..clip.bottom().0 {
            for x in clip.origin.x.0..clip.right().0 {
                if let Some(index) = self.slice_index(x, y) {
                    self.pixels[index] = word;
                }
            }
        }
    }

    /// Blend `color` over one pixel with 8-bit `coverage`, clipped.
    pub fn blend_pixel(&mut self, x: i32, y: i32, coverage: u8, color: Rgba) {
        if coverage == 0 {
            return;
        }
        if let Some(index) = self.index(x, y) {
            self.pixels[index] = fontkit::blend_over(coverage, color.to_rgb(), self.pixels[index]);
        }
    }

    /// Draw the original rectangle's one-pixel outline, clipped to the canvas.
    /// Clipping does not invent a new edge where the original edge was outside.
    pub fn stroke_rect(&mut self, rect: Rect<Pixels>, color: Rgba) {
        if rect.intersection(self.clip_rect()).is_none() {
            return;
        }
        let right = rect.right().0.saturating_sub(1);
        let bottom = rect.bottom().0.saturating_sub(1);
        self.fill_rect(
            Rect {
                origin: rect.origin,
                size: Size {
                    width: rect.size.width,
                    height: Pixels(1),
                },
            },
            color,
        );
        self.fill_rect(
            Rect {
                origin: Point {
                    x: rect.origin.x,
                    y: Pixels(bottom),
                },
                size: Size {
                    width: rect.size.width,
                    height: Pixels(1),
                },
            },
            color,
        );
        self.fill_rect(
            Rect {
                origin: rect.origin,
                size: Size {
                    width: Pixels(1),
                    height: rect.size.height,
                },
            },
            color,
        );
        self.fill_rect(
            Rect {
                origin: Point {
                    x: Pixels(right),
                    y: rect.origin.y,
                },
                size: Size {
                    width: Pixels(1),
                    height: rect.size.height,
                },
            },
            color,
        );
    }

    /// Draw an antialiased text run. `origin` is the top-left of the line box;
    /// the baseline is derived from the font metrics. The run's own background
    /// rectangle is filled with `bg` first (so a single-glyph reverse-video
    /// cursor cell still works), then each glyph's coverage is blended
    /// source-over into the canvas.
    ///
    /// Returns the run's full horizontal advance in pixels. `scale` keeps its
    /// historical 1..=2 meaning; it now selects an em size instead of a bitmap
    /// multiplier (see [`crate::text::px_for_scale`]).
    pub fn draw_text(
        &mut self,
        origin: Point<Pixels>,
        text: &str,
        fg: Rgba,
        bg: Rgba,
        scale: u32,
    ) -> u32 {
        self.draw_text_sized(origin, text, fg, bg, text::px_for_scale(scale))
    }

    /// [`Self::draw_text`] at an explicit em size in pixels.
    pub fn draw_text_sized(
        &mut self,
        origin: Point<Pixels>,
        text: &str,
        fg: Rgba,
        bg: Rgba,
        px: u8,
    ) -> u32 {
        if self.width() <= 0 || self.height() <= 0 {
            return 0;
        }
        let Some(mut raster) = AaFont::embedded() else {
            return 0;
        };
        let ascent = raster.ascent(px);
        let line = (ascent + raster.descent(px) + text::LEADING).max(1);
        let mut total = 0i32;
        for codepoint in text.chars().take(MAX_TEXT_CHARS) {
            total = total.saturating_add(raster.advance(codepoint, px));
        }
        if total > 0 {
            self.fill_rect(
                Rect {
                    origin,
                    size: Size {
                        width: Pixels(total),
                        height: Pixels(line),
                    },
                },
                bg,
            );
        }
        let mut pen = 0i32;
        for codepoint in text.chars().take(MAX_TEXT_CHARS) {
            match raster.rasterize(codepoint, px) {
                Ok(glyph) => {
                    let origin_x = origin
                        .x
                        .0
                        .saturating_add(pen)
                        .saturating_add(i32::from(glyph.left));
                    let origin_y = origin
                        .y
                        .0
                        .saturating_add(ascent)
                        .saturating_sub(i32::from(glyph.top));
                    let width = u32::from(glyph.width);
                    let height = u32::from(glyph.height);
                    for row in 0..height {
                        for col in 0..width {
                            let coverage = glyph.coverage_at(col as usize, row as usize);
                            if coverage == 0 {
                                continue;
                            }
                            let x = origin_x.saturating_add(col as i32);
                            let y = origin_y.saturating_add(row as i32);
                            if let Some(index) = self.index(x, y) {
                                let destination = self.pixels[index];
                                self.pixels[index] =
                                    fontkit::blend_over(coverage, fg.to_rgb(), destination);
                            }
                        }
                    }
                    pen = pen.saturating_add(glyph.advance_q6 >> 6);
                }
                Err(_) => {
                    // A refusal draws no ink but keeps the run's spacing.
                    pen = pen.saturating_add(raster.advance(codepoint, px));
                }
            }
        }
        total.max(0) as u32
    }

    /// Horizontal advance of `text` at a historical `scale`.
    pub fn measure_text(&self, text: &str, scale: u32) -> u32 {
        self.measure_text_sized(text, text::px_for_scale(scale))
    }

    /// Horizontal advance of `text` at an explicit em size.
    pub fn measure_text_sized(&self, text: &str, px: u8) -> u32 {
        AaFont::embedded()
            .map(|font| font.measure(text, px).max(0) as u32)
            .unwrap_or(0)
    }

    pub fn pixel(&self, x: Pixels, y: Pixels) -> Option<u32> {
        let index = self.index(x.0, y.0)?;
        Some(self.pixels[index])
    }
}
