//! The panel below the programs that says what the system is doing.
//!
//! A program keeps the size of its first window while it lives, so no program
//! ever gets this band, also while there is nothing to say.

use user_gpui::shape::area;
use user_gpui::text::{BODY_PX, CAPTION_PX, LINE_HEIGHT};
use user_gpui::widgets::{self, State, ToolbarButton};
use user_gpui::{Bounds, Canvas, Pixels, Point, Size, px, tab_strip};

use crate::steps::{SHOWN, Steps};

const TITLE: &str = "Qué está haciendo el sistema";
const RETRY: &str = "Reintentar";

/// Between the programs and the panel.
const GAP: i32 = 4;
const PAD: i32 = 8;
const TITLE_H: i32 = 26;
const HEIGHT: i32 = PAD + TITLE_H + SHOWN as i32 * LINE_HEIGHT + PAD;
const SIDE: i32 = 14;
const MARK_W: i32 = 72;
const RETRY_W: i32 = 96;
const RETRY_H: i32 = 24;

/// The parts of the content panel on a desktop of this size.
pub struct Place {
    /// What the programs get.
    pub above: Bounds<Pixels>,
    pub frame: Bounds<Pixels>,
    pub retry: Bounds<Pixels>,
}

impl Place {
    pub fn new(size: Size<Pixels>) -> Self {
        let content = tab_strip::content(size);
        let (x, y) = (content.origin.x.0, content.origin.y.0);
        let (width, height) = (content.size.width.0, content.size.height.0);
        let top = content.bottom().0 - HEIGHT;
        Place {
            above: area(x, y, width, (height - HEIGHT - GAP).max(0)),
            frame: area(x, top, width, HEIGHT),
            retry: area(x + width - SIDE - RETRY_W, top + PAD, RETRY_W, RETRY_H),
        }
    }
}

pub fn paint(canvas: &mut Canvas<'_>, steps: &Steps) {
    let place = Place::new(canvas.size());
    canvas.fill_rect(place.frame, widgets::PANEL);
    let x = place.frame.origin.x.0 + SIDE;
    let y = place.frame.origin.y.0 + PAD;
    let label = |canvas: &mut Canvas<'_>, x, y, text: &str, ink| {
        let at = Point { x: px(x), y: px(y) };
        canvas.draw_text_sized(at, text, ink, widgets::PANEL, BODY_PX);
    };
    label(canvas, x, y + 4, TITLE, widgets::TEXT);
    if steps.can_retry() {
        ToolbarButton::new(RETRY, State::Normal, true).paint(canvas, place.retry);
    }
    let last = steps.lines().len().saturating_sub(1);
    for (row, step) in steps.lines().iter().enumerate() {
        let y = y + TITLE_H + row as i32 * LINE_HEIGHT;
        if step.is_error() {
            paint_error(canvas, x, y, step.mark());
        } else {
            label(canvas, x, y, step.mark(), widgets::MUTED);
        }
        // The newest one is what is going on.
        let is_news = row == last || step.is_error();
        let ink = if is_news {
            widgets::TEXT
        } else {
            widgets::MUTED
        };
        label(canvas, x + MARK_W, y, step.text(), ink);
    }
}

/// The mark on red, which is too dark for letters on this ground.
fn paint_error(canvas: &mut Canvas<'_>, x: i32, y: i32, mark: &str) {
    let width = canvas.measure_text_sized(mark, CAPTION_PX) as i32;
    canvas.fill_rounded(
        area(x - 4, y, width + 8, LINE_HEIGHT - 2),
        3,
        3,
        widgets::DANGER,
    );
    let at = Point {
        x: px(x),
        y: px(y + 1),
    };
    canvas.draw_text_sized(at, mark, widgets::TEXT, widgets::DANGER, CAPTION_PX);
}

#[cfg(test)]
mod tests {
    use super::*;
    use user_gpui::AaFont;
    use user_gpui::tab_strip::Layout;

    #[test]
    fn the_panel_is_below_the_programs_and_clear_of_the_strip() {
        for (width, height) in [(864, 600), (1024, 768), (1280, 800)] {
            let size = area(0, 0, width, height).size;
            let place = Place::new(size);
            let content = tab_strip::content(size);
            assert_eq!(content.intersection(place.frame), Some(place.frame));
            assert_eq!(content.intersection(place.above), Some(place.above));
            assert_eq!(place.above.intersection(place.frame), None);
            assert_eq!(place.frame.intersection(place.retry), Some(place.retry));
            assert_eq!(
                place.frame.intersection(Layout::new(width, 0, None).system),
                None
            );
            assert!(place.above.size.height.0 >= 360, "{height}");
        }
    }

    /// On the narrowest desktop, with one of the kernel's longest lines.
    #[test]
    fn the_texts_fit() {
        let font = AaFont::embedded().unwrap();
        let place = Place::new(area(0, 0, 864, 600).size);
        let text = "Rechazado: Red inalambrica, este sistema no puede comprobar firmas";
        let room = place.frame.size.width.0 - 2 * SIDE - MARK_W;
        assert!(font.measure(text, BODY_PX) <= room);
        assert!(font.measure("en curso", BODY_PX) < MARK_W);
        assert!(font.measure(RETRY, CAPTION_PX) <= RETRY_W - 12);
        let title_end = SIDE + font.measure(TITLE, BODY_PX);
        assert!(place.frame.origin.x.0 + title_end < place.retry.origin.x.0);
    }
}
