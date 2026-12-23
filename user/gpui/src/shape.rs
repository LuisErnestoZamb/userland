//! Antialiased curves and thin strokes over [`Canvas`], in fixed point.
//!
//! Every primitive turns a distance into 8-bit coverage and blends it over
//! the pixel already in the surface, the way `fontkit` blends glyphs. The
//! arithmetic is integer only (1/256 px units, [`q8`]): ring 3 has no float
//! guarantee worth relying on, and the target stops at SSSE3.
//!
//! Curves cost a square root per pixel, so only the pixels of a corner or a
//! stroke's bounding box go through it; straight interiors use `fill_rect`.

use crate::canvas::Canvas;
use crate::color::Rgba;
use crate::geometry::{Pixels, Point, Rect, Size};

/// One pixel in the 1/256 px units the strokes use.
pub const ONE: i32 = 256;
const HALF: i32 = ONE / 2;

/// A whole-pixel coordinate in 1/256 px units. `q8(n)` is the *edge* between
/// pixels `n - 1` and `n`; the centre of pixel `n` is `q8(n) + ONE / 2`.
pub const fn q8(pixels: i32) -> i32 {
    pixels.saturating_mul(ONE)
}

/// Which corner of a rectangle a curved block belongs to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// What part of a corner block is painted, relative to its quarter circle.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arc {
    /// The quarter disc: a convex rounded corner.
    Inside,
    /// What the quarter disc leaves: a concave flare, or the mask that rounds
    /// a rectangle painted earlier.
    Outside,
    /// A one-pixel line along the inside of the quarter circle.
    Line,
}

/// Coverage of a pixel whose centre is `signed` (1/256 px) inside an edge;
/// negative is outside.
const fn edge_coverage(signed: i64) -> u8 {
    let level = signed + HALF as i64;
    if level <= 0 {
        0
    } else if level >= ONE as i64 {
        255
    } else {
        (level * 255 / ONE as i64) as u8
    }
}

fn length(dx: i64, dy: i64) -> i64 {
    // Both operands are bounded by the i32 inputs, so the sum fits u64.
    (dx.unsigned_abs().pow(2) + dy.unsigned_abs().pow(2)).isqrt() as i64
}

impl Canvas<'_> {
    /// Paint one `radius`×`radius` corner block whose top-left is `(x, y)`.
    pub fn corner(&mut self, x: i32, y: i32, radius: i32, corner: Corner, arc: Arc, color: Rgba) {
        // The circle's centre is the block corner diagonally opposite.
        let (centre_x, centre_y) = match corner {
            Corner::TopLeft => (radius, radius),
            Corner::TopRight => (0, radius),
            Corner::BottomLeft => (radius, 0),
            Corner::BottomRight => (0, 0),
        };
        let edge = i64::from(q8(radius));
        for row in 0..radius {
            for column in 0..radius {
                let distance = length(
                    i64::from(q8(column) + HALF - q8(centre_x)),
                    i64::from(q8(row) + HALF - q8(centre_y)),
                );
                let coverage = match arc {
                    Arc::Inside => edge_coverage(edge - distance),
                    Arc::Outside => edge_coverage(distance - edge),
                    Arc::Line => {
                        let middle = edge - i64::from(HALF);
                        edge_coverage(i64::from(HALF) - (distance - middle).abs())
                    }
                };
                self.blend_pixel(
                    x.saturating_add(column),
                    y.saturating_add(row),
                    coverage,
                    color,
                );
            }
        }
    }

    /// Fill `frame` with its top and/or bottom corners rounded.
    pub fn fill_rounded(
        &mut self,
        frame: Rect<Pixels>,
        radius_top: i32,
        radius_bottom: i32,
        color: Rgba,
    ) {
        let (x, y, w, h) = parts(frame);
        if w <= 0 || h <= 0 {
            return;
        }
        let top = radius_top.clamp(0, (w / 2).min(h));
        let bottom = radius_bottom.clamp(0, (w / 2).min(h - top));
        self.fill_rect(area(x + top, y, w - 2 * top, top), color);
        self.fill_rect(area(x, y + top, w, h - top - bottom), color);
        self.fill_rect(
            area(x + bottom, y + h - bottom, w - 2 * bottom, bottom),
            color,
        );
        self.corner(x, y, top, Corner::TopLeft, Arc::Inside, color);
        self.corner(x + w - top, y, top, Corner::TopRight, Arc::Inside, color);
        let base = y + h - bottom;
        self.corner(x, base, bottom, Corner::BottomLeft, Arc::Inside, color);
        self.corner(
            x + w - bottom,
            base,
            bottom,
            Corner::BottomRight,
            Arc::Inside,
            color,
        );
    }

    /// A one-pixel rounded outline just inside `frame`.
    pub fn stroke_rounded(&mut self, frame: Rect<Pixels>, radius: i32, color: Rgba) {
        let (x, y, w, h) = parts(frame);
        if w <= 0 || h <= 0 {
            return;
        }
        let r = radius.clamp(0, (w / 2).min(h / 2));
        // Lines and arcs own disjoint pixels, so no joint is blended twice.
        self.fill_rect(area(x + r, y, w - 2 * r, 1), color);
        self.fill_rect(area(x + r, y + h - 1, w - 2 * r, 1), color);
        self.fill_rect(area(x, y + r, 1, h - 2 * r), color);
        self.fill_rect(area(x + w - 1, y + r, 1, h - 2 * r), color);
        self.corner(x, y, r, Corner::TopLeft, Arc::Line, color);
        self.corner(x + w - r, y, r, Corner::TopRight, Arc::Line, color);
        self.corner(x, y + h - r, r, Corner::BottomLeft, Arc::Line, color);
        self.corner(
            x + w - r,
            y + h - r,
            r,
            Corner::BottomRight,
            Arc::Line,
            color,
        );
    }

    /// Round the four corners of an already painted `frame` by painting
    /// `around` over what lies outside the curve.
    pub fn round_off(&mut self, frame: Rect<Pixels>, radius: i32, around: Rgba) {
        let (x, y, w, h) = parts(frame);
        let r = radius.clamp(0, (w / 2).min(h / 2).max(0));
        self.corner(x, y, r, Corner::TopLeft, Arc::Outside, around);
        self.corner(x + w - r, y, r, Corner::TopRight, Arc::Outside, around);
        self.corner(x, y + h - r, r, Corner::BottomLeft, Arc::Outside, around);
        self.corner(
            x + w - r,
            y + h - r,
            r,
            Corner::BottomRight,
            Arc::Outside,
            around,
        );
    }

    /// A round-capped line of `width` between two points, all in 1/256 px.
    /// Equal endpoints draw a dot of diameter `width`.
    pub fn stroke_line(&mut self, from: (i32, i32), to: (i32, i32), width: i32, color: Rgba) {
        // Refuse far-off endpoints: within this range no product below can
        // leave i64, and no surface is wider than 1280 px.
        const LIMIT: i32 = q8(2048);
        let near = |value: i32| (-LIMIT..=LIMIT).contains(&value);
        if ![from.0, from.1, to.0, to.1].into_iter().all(near) || !(0..=LIMIT).contains(&width) {
            return;
        }
        let half = i64::from(width / 2);
        let reach = width / 2 + ONE;
        let first = |a: i32, b: i32| (a.min(b) - reach).div_euclid(ONE);
        let last = |a: i32, b: i32| (a.max(b) + reach).div_euclid(ONE);
        let columns = first(from.0, to.0).max(0)..=last(from.0, to.0).min(self.size().width.0 - 1);
        let rows = first(from.1, to.1).max(0)..=last(from.1, to.1).min(self.size().height.0 - 1);
        let along = (
            i64::from(to.0) - i64::from(from.0),
            i64::from(to.1) - i64::from(from.1),
        );
        let squared = along.0 * along.0 + along.1 * along.1;
        for y in rows {
            for x in columns.clone() {
                let dx = i64::from(q8(x) + HALF) - i64::from(from.0);
                let dy = i64::from(q8(y) + HALF) - i64::from(from.1);
                // Project onto the segment, clamped to its ends.
                let dot = (dx * along.0 + dy * along.1).clamp(0, squared);
                let (near_x, near_y) = if squared == 0 {
                    (0, 0)
                } else {
                    (along.0 * dot / squared, along.1 * dot / squared)
                };
                let distance = length(dx - near_x, dy - near_y);
                self.blend_pixel(x, y, edge_coverage(half - distance), color);
            }
        }
    }
}

fn parts(frame: Rect<Pixels>) -> (i32, i32, i32, i32) {
    (
        frame.origin.x.0,
        frame.origin.y.0,
        frame.size.width.0,
        frame.size.height.0,
    )
}

/// A rectangle from plain integers.
pub(crate) const fn area(x: i32, y: i32, width: i32, height: i32) -> Rect<Pixels> {
    Rect {
        origin: Point {
            x: Pixels(x),
            y: Pixels(y),
        },
        size: Size {
            width: Pixels(width),
            height: Pixels(height),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: i32 = 32;
    const H: i32 = 32;
    const INK: Rgba = Rgba::from_rgb(0xFFFFFF);

    fn paint(f: impl FnOnce(&mut Canvas<'_>)) -> Vec<u32> {
        let mut pixels = vec![0u32; (W * H) as usize];
        f(&mut Canvas::new(&mut pixels, area(0, 0, W, H).size));
        pixels
    }

    fn at(pixels: &[u32], x: i32, y: i32) -> u32 {
        pixels[(y * W + x) as usize]
    }

    #[test]
    fn a_rounded_fill_is_solid_inside_empty_at_the_corner_and_soft_between() {
        let pixels = paint(|canvas| canvas.fill_rounded(area(4, 4, 20, 20), 8, 0, INK));
        assert_eq!(at(&pixels, 14, 14), 0xFFFFFF);
        assert_eq!(at(&pixels, 12, 4), 0xFFFFFF, "the flat top is solid");
        assert_eq!(at(&pixels, 4, 4), 0, "the corner pixel is outside");
        assert_eq!(at(&pixels, 4, 23), 0xFFFFFF, "the square bottom stays");
        let soft = (4..12)
            .flat_map(|y| (4..12).map(move |x| (x, y)))
            .filter(|&(x, y)| !matches!(at(&pixels, x, y), 0 | 0xFFFFFF))
            .count();
        assert!(soft >= 6, "an antialiased corner needs soft pixels: {soft}");
        // Left/right mirror symmetry, and nothing beyond the frame.
        for y in 0..H {
            for x in 0..W {
                if (4..24).contains(&x) && (4..24).contains(&y) {
                    assert_eq!(at(&pixels, x, y), at(&pixels, 27 - x, y));
                } else {
                    assert_eq!(at(&pixels, x, y), 0, "painted outside at {x},{y}");
                }
            }
        }
    }

    /// A disc and its complement cover every pixel exactly once: that is what
    /// lets a flare meet the shape below it without a seam.
    #[test]
    fn inside_and_outside_are_complements() {
        for corner in [
            Corner::TopLeft,
            Corner::TopRight,
            Corner::BottomLeft,
            Corner::BottomRight,
        ] {
            let inside = paint(|canvas| canvas.corner(0, 0, 8, corner, Arc::Inside, INK));
            let outside = paint(|canvas| canvas.corner(0, 0, 8, corner, Arc::Outside, INK));
            for y in 0..8 {
                for x in 0..8 {
                    let sum = (at(&inside, x, y) & 0xFF) + (at(&outside, x, y) & 0xFF);
                    assert!((254..=255).contains(&sum), "{corner:?} {x},{y}: {sum}");
                }
            }
        }
    }

    #[test]
    fn an_axis_aligned_hairline_on_pixel_centres_is_crisp() {
        let pixels = paint(|canvas| {
            canvas.stroke_line(
                (q8(5) + HALF, q8(9) + HALF),
                (q8(15) + HALF, q8(9) + HALF),
                ONE,
                INK,
            );
        });
        for x in 5..=15 {
            assert_eq!(at(&pixels, x, 9), 0xFFFFFF);
            assert_eq!(at(&pixels, x, 8), 0);
            assert_eq!(at(&pixels, x, 10), 0);
        }
    }

    #[test]
    fn a_diagonal_is_symmetric_and_antialiased() {
        let pixels = paint(|canvas| canvas.stroke_line((q8(6), q8(6)), (q8(14), q8(14)), ONE, INK));
        let mut soft = 0;
        for y in 0..20 {
            for x in 0..20 {
                assert_eq!(at(&pixels, x, y), at(&pixels, y, x));
                assert_eq!(at(&pixels, x, y), at(&pixels, 19 - x, 19 - y));
                soft += usize::from(!matches!(at(&pixels, x, y), 0 | 0xFFFFFF));
            }
        }
        assert!(soft >= 14, "a diagonal needs soft pixels: {soft}");
    }

    /// Hostile and degenerate geometry clips; it never panics or wraps.
    #[test]
    fn hostile_geometry_is_clipped() {
        let pixels = paint(|canvas| {
            canvas.fill_rounded(area(0, 0, 0, -4), 8, 8, INK);
            canvas.stroke_rounded(area(0, 0, -1, 9), 3, INK);
            canvas.round_off(area(0, 0, -9, -9), 8, INK);
            canvas.stroke_line((i32::MIN, 0), (i32::MAX, 0), ONE, INK);
            canvas.stroke_line((q8(-40), q8(-40)), (q8(-2), q8(60)), ONE, INK);
            canvas.corner(i32::MAX, i32::MAX, 4, Corner::TopLeft, Arc::Outside, INK);
        });
        assert!(pixels.iter().all(|&pixel| pixel == 0));
    }
}
