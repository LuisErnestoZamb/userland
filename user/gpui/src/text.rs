//! One type scale and one spacing scale for the ring-3 UI, named from the
//! ratified theme (`mmpolicy/src/theme.rs`) instead of scattered magic
//! numbers. `draw_text`'s historical `scale` argument maps onto this scale.

pub use mmpolicy::theme::{CAPTION_TEXT_SIZE, TITLE_TEXT_SIZE, UI_TEXT_SIZE};

/// Body/UI text size in pixels (the desktop's chat, editor and terminal).
pub const BODY_PX: u8 = UI_TEXT_SIZE;
/// Caption text size (button labels, chips, hints).
pub const CAPTION_PX: u8 = CAPTION_TEXT_SIZE;
/// Title text size (window titles, tab labels).
pub const TITLE_PX: u8 = TITLE_TEXT_SIZE;

/// Leading added below the ascent+descent line box.
pub const LEADING: i32 = 2;
/// Body line height at [`BODY_PX`]: DejaVu 13 px is ascent 12 + descent 3,
/// plus [`LEADING`]. The host tests tie this to the real font metrics.
pub const LINE_HEIGHT: i32 = 17;

/// The em size [`crate::Canvas::draw_text`] uses for a historical `scale`
/// argument. Scale is clamped to 1..=2 as before; 2 doubles to a heading.
pub fn px_for_scale(scale: u32) -> u8 {
    match scale {
        0 | 1 => BODY_PX,
        _ => BODY_PX.saturating_mul(2),
    }
}
