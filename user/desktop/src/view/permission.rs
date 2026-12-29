//! The question about a folder. It is painted on the desktop, as the settings
//! are: the program that asks is told to hide its window meanwhile.

use user_app::Text;
use user_gpui::shape::area;
use user_gpui::text::{CAPTION_PX, TITLE_PX};
use user_gpui::widgets::{self, State, ToolbarButton};
use user_gpui::{Bounds, Canvas, Pixels, Point, px};

use crate::lang::{Lang, fill};
use crate::permission::{self, Button, Question};

const WIDTH: i32 = 480;
const HEIGHT: i32 = 140;
const PAD: i32 = 20;
const GAP: i32 = 12;
const BUTTON_H: i32 = 32;
const RADIUS: i32 = 8;

/// Its rectangles on the desktop.
pub struct Place {
    pub frame: Bounds<Pixels>,
    pub buttons: [Bounds<Pixels>; Button::ALL.len()],
}

impl Place {
    /// In the middle of `panel`.
    pub fn new(panel: Bounds<Pixels>) -> Self {
        let x = panel.origin.x.0 + (panel.size.width.0 - WIDTH) / 2;
        let y = panel.origin.y.0 + (panel.size.height.0 - HEIGHT) / 2;
        let width = (WIDTH - 2 * PAD - 2 * GAP) / 3;
        Place {
            frame: area(x, y, WIDTH, HEIGHT),
            buttons: core::array::from_fn(|at| {
                let left = x + PAD + at as i32 * (width + GAP);
                area(left, y + 56, width, BUTTON_H)
            }),
        }
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<Button> {
        let mut buttons = self.buttons.iter().zip(Button::ALL);
        let (_, button) = buttons.find(|(frame, _)| frame.contains(px(x), px(y)))?;
        Some(button)
    }
}

pub fn text(question: &Question, lang: Lang) -> Text<96> {
    let folder = permission::title(lang, question.folder);
    let name = question.name.title();
    fill(lang.texts().ask_folder, &[&name, &folder])
}

pub fn paint(canvas: &mut Canvas<'_>, question: &Question, panel: Bounds<Pixels>, lang: Lang) {
    let place = Place::new(panel);
    let (x, y) = (place.frame.origin.x.0 + PAD, place.frame.origin.y.0);
    canvas.fill_rounded(place.frame, RADIUS, RADIUS, widgets::RAISED);
    canvas.stroke_rounded(place.frame, RADIUS, widgets::BORDER);
    let mut line = |y: i32, text: &str, ink, size| {
        let at = Point { x: px(x), y: px(y) };
        canvas.draw_text_sized(at, text, ink, widgets::RAISED, size);
    };
    line(
        y + 18,
        text(question, lang).as_str(),
        widgets::TEXT,
        TITLE_PX,
    );
    line(
        y + 104,
        lang.texts().always_note,
        widgets::MUTED,
        CAPTION_PX,
    );
    for (frame, button) in place.buttons.into_iter().zip(Button::ALL) {
        if button.is_available() {
            let selected = button == question.selected;
            ToolbarButton::new(button.title(lang), State::Normal, selected).paint(canvas, frame);
        } else {
            paint_unavailable(canvas, button.title(lang), frame);
        }
    }
}

/// Only its outline and a dim title.
fn paint_unavailable(canvas: &mut Canvas<'_>, title: &str, frame: Bounds<Pixels>) {
    canvas.stroke_rect(frame, widgets::BORDER);
    let width = canvas.measure_text_sized(title, CAPTION_PX) as i32;
    let at = Point {
        x: px(frame.origin.x.0 + (frame.size.width.0 - width) / 2),
        y: px(frame.origin.y.0 + (BUTTON_H - widgets::font_line(CAPTION_PX)) / 2),
    };
    canvas.draw_text_sized(at, title, widgets::MUTED, widgets::RAISED, CAPTION_PX);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::programs::Name;
    use user_app::protocol::Folder;
    use user_gpui::AaFont;

    #[test]
    fn every_text_fits() {
        let font = AaFont::embedded().unwrap();
        let mut question = Question {
            pid: 1,
            name: Name::parse(b"WWWWWWWW").unwrap(),
            folder: Folder::Documents,
            place: 0,
            selected: Button::No,
        };
        for lang in Lang::ALL {
            for folder in [Folder::Documents, Folder::Downloads] {
                question.folder = folder;
                let text = text(&question, lang);
                let width = font.measure(text.as_str(), TITLE_PX);
                assert!(width <= WIDTH - 2 * PAD, "{}: {width}", text.as_str());
            }
            assert!(font.measure(lang.texts().always_note, CAPTION_PX) <= WIDTH - 2 * PAD);
        }
        let place = Place::new(area(4, 70, 856, 378));
        for (frame, button) in place.buttons.iter().zip(Button::ALL) {
            let room = frame.size.width.0 - 8;
            for lang in Lang::ALL {
                assert!(font.measure(button.title(lang), CAPTION_PX) <= room);
            }
            let at = (frame.origin.x.0 + 3, frame.origin.y.0 + 3);
            assert_eq!(place.hit(at.0, at.1), Some(button));
        }
        assert_eq!(
            place.hit(place.frame.origin.x.0, place.frame.origin.y.0),
            None
        );
    }
}
