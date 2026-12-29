//! Where the pointer is, and what the left button does there.

use user_gpui::{Pixels, Size};

/// How far to a side the pointer goes with the button down before it is a drag.
/// A click between two tabs, by a hand that is not still, moves neither.
const DRAG_PX: i32 = 8;

/// What the left button did in one record.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Button {
    /// Nothing: the pointer moved, or another button changed.
    Same,
    Pressed,
    /// It went up near where it went down.
    Released,
    /// It went up somewhere else.
    Dropped,
}

/// The kernel sends relative movements, and both ends stop at the panel's edges.
pub struct Pointer {
    pub x: i32,
    pub y: i32,
    /// Where the left button went down, while it is.
    pressed_x: Option<i32>,
}

impl Pointer {
    /// In the middle, where the kernel puts it.
    pub fn new(size: Size<Pixels>) -> Self {
        Pointer {
            x: size.width.0 / 2,
            y: size.height.0 / 2,
            pressed_x: None,
        }
    }

    /// Apply one record.
    pub fn apply(&mut self, size: Size<Pixels>, dx: i32, dy: i32, buttons: u32) -> Button {
        self.x = self.x.saturating_add(dx).clamp(0, size.width.0 - 1);
        self.y = self.y.saturating_add(dy).clamp(0, size.height.0 - 1);
        let is_down = buttons & 1 != 0;
        match self.pressed_x {
            None if is_down => {
                self.pressed_x = Some(self.x);
                Button::Pressed
            }
            Some(from) if !is_down => {
                self.pressed_x = None;
                if self.x.abs_diff(from) >= DRAG_PX as u32 {
                    Button::Dropped
                } else {
                    Button::Released
                }
            }
            _ => Button::Same,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use user_gpui::px;

    const SIZE: Size<Pixels> = Size {
        width: px(1280),
        height: px(800),
    };

    #[test]
    fn it_stops_at_the_edges() {
        let mut pointer = Pointer::new(SIZE);
        assert_eq!((pointer.x, pointer.y), (640, 400));
        pointer.apply(SIZE, i32::MAX, i32::MIN, 0);
        assert_eq!((pointer.x, pointer.y), (1279, 0));
        pointer.apply(SIZE, i32::MIN, i32::MAX, 0);
        assert_eq!((pointer.x, pointer.y), (0, 799));
    }

    #[test]
    fn a_click_is_not_a_drag() {
        let mut pointer = Pointer::new(SIZE);
        assert_eq!(pointer.apply(SIZE, 5, 0, 0), Button::Same);
        // The right button, and then the left one too.
        assert_eq!(pointer.apply(SIZE, 0, 0, 2), Button::Same);
        assert_eq!(pointer.apply(SIZE, 0, 0, 3), Button::Pressed);
        assert_eq!(pointer.apply(SIZE, DRAG_PX - 1, 300, 1), Button::Same);
        assert_eq!(pointer.apply(SIZE, 0, 0, 0), Button::Released);
        assert_eq!(pointer.apply(SIZE, 0, 0, 0), Button::Same);
    }

    #[test]
    fn a_drag_ends_far_from_where_it_began() {
        for step in [DRAG_PX, -DRAG_PX] {
            let mut pointer = Pointer::new(SIZE);
            assert_eq!(pointer.apply(SIZE, 0, 0, 1), Button::Pressed);
            assert_eq!(pointer.apply(SIZE, step, 0, 1), Button::Same);
            assert_eq!(pointer.apply(SIZE, 0, 0, 0), Button::Dropped);
            // There and back again.
            assert_eq!(pointer.apply(SIZE, 0, 0, 1), Button::Pressed);
            assert_eq!(pointer.apply(SIZE, step, 0, 1), Button::Same);
            assert_eq!(pointer.apply(SIZE, -step, 0, 0), Button::Released);
        }
    }
}
