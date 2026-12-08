//! Reusable ring-3 widgets: toolbar, status bar, input bar, button, list row,
//! scrollbar and glyph-free icons — all painted over the bounded [`Canvas`]
//! with the ratified theme's palette, spacing and type scale.
//!
//! The compositor's surface has **no alpha channel** (`kernel/src/gfx/surface.rs`
//! stores opaque `u32`s) and the theme's shadow constants are unused here: this
//! module deliberately expresses hierarchy with fills, one-pixel borders and
//! spacing instead of shadows or gradients (the honest constraint).

use crate::canvas::Canvas;
use crate::color::Rgba;
use crate::geometry::{Bounds, Pixels, Point, Rect, Size};
use crate::text;
use mmpolicy::theme;

/// Toolbar/title band height inside a client (matches the window title bar).
pub const HEADER_H: i32 = mmpolicy::WINDOW_TITLE_HEIGHT as i32;
/// Bottom status/input bar height.
pub const BAR_H: i32 = 28;
/// Default content inset.
pub const PAD: i32 = theme::SPACE_M as i32;
/// Default gap between sibling controls.
pub const GAP: i32 = theme::SPACE_S as i32;
/// Input field height (one 13 px line box plus a hairline on each side).
pub const FIELD_H: i32 = 18;
/// Send button width.
pub const SEND_W: i32 = 40;
/// Scrollbar track width.
pub const TRACK_W: i32 = 3;

pub const PANEL: Rgba = Rgba::from_rgb(theme::PANEL);
pub const RAISED: Rgba = Rgba::from_rgb(theme::PANEL_RAISED);
pub const SUNKEN: Rgba = Rgba::from_rgb(theme::SURFACE_SUNKEN);
pub const HEADER: Rgba = Rgba::from_rgb(theme::CHIP_ACTIVE);
pub const TEXT: Rgba = Rgba::from_rgb(theme::TEXT);
pub const MUTED: Rgba = Rgba::from_rgb(theme::TEXT_MUTED);
pub const BORDER: Rgba = Rgba::from_rgb(theme::BORDER);
pub const ACCENT: Rgba = Rgba::from_rgb(theme::ACCENT);
pub const TERMINAL_TEXT: Rgba = Rgba::from_rgb(theme::TERMINAL_TEXT);
/// The current/selected list row band (used by [`list_row`]).
pub const ROW: Rgba = Rgba::from_rgb(theme::blend(theme::PANEL, theme::PANEL_RAISED, 70));

/// Interactive visual state. The caller supplies the state explicitly: the
/// small GPUI window has no pointer route yet, so its widgets use semantic
/// state (busy/disabled); the presenter-owned chrome maps real pointer hover
/// and press onto the same tokens.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Normal,
    Hover,
    Pressed,
    Disabled,
}

impl State {
    /// Derive a button state from pointer edges and an enabled flag.
    pub const fn from_pointer(hovered: bool, pressed: bool, enabled: bool) -> Self {
        if !enabled {
            Self::Disabled
        } else if pressed {
            Self::Pressed
        } else if hovered {
            Self::Hover
        } else {
            Self::Normal
        }
    }

    /// The fill word for a role at this state.
    pub const fn surface(self, base: u32) -> Rgba {
        let word = match self {
            Self::Normal => base,
            Self::Hover => theme::hover(base),
            Self::Pressed => theme::press(base),
            Self::Disabled => theme::blend(base, theme::PANEL, 55),
        };
        Rgba::from_rgb(word)
    }
}

fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect<Pixels> {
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

/// A simple, font-free icon drawn from solid rectangles.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Chat,
    Editor,
    Terminal,
}

/// Paint an 8×10 icon whose top-left is `at`.
pub fn paint_icon(canvas: &mut Canvas<'_>, at: Point<Pixels>, icon: Icon, color: Rgba) {
    let x = at.x.0;
    let y = at.y.0;
    match icon {
        Icon::Chat => {
            canvas.fill_rect(rect(x, y + 1, 8, 6), color);
            canvas.fill_rect(rect(x + 1, y + 7, 2, 2), color);
            canvas.fill_rect(rect(x + 3, y + 3, 1, 1), Rgba::from_rgb(theme::CHIP_ACTIVE));
            canvas.fill_rect(rect(x + 5, y + 3, 1, 1), Rgba::from_rgb(theme::CHIP_ACTIVE));
        }
        Icon::Editor => {
            canvas.stroke_rect(rect(x, y + 1, 7, 9), color);
            canvas.fill_rect(rect(x + 2, y + 3, 3, 1), color);
            canvas.fill_rect(rect(x + 2, y + 5, 3, 1), color);
            canvas.fill_rect(rect(x + 2, y + 7, 2, 1), color);
        }
        Icon::Terminal => {
            canvas.stroke_rect(rect(x, y + 1, 8, 8), color);
            canvas.fill_rect(rect(x + 2, y + 3, 1, 1), color);
            canvas.fill_rect(rect(x + 3, y + 4, 1, 1), color);
            canvas.fill_rect(rect(x + 2, y + 5, 1, 1), color);
            canvas.fill_rect(rect(x + 4, y + 6, 3, 1), color);
        }
    }
}

/// A labelled button. `primary` uses the accent role; otherwise the raised
/// panel role. Labels use the caption size and are centred.
pub struct Button<'a> {
    pub label: &'a str,
    pub state: State,
    pub primary: bool,
}

impl<'a> Button<'a> {
    pub const fn new(label: &'a str, state: State, primary: bool) -> Self {
        Self {
            label,
            state,
            primary,
        }
    }

    pub fn paint(&self, canvas: &mut Canvas<'_>, frame: Rect<Pixels>) {
        let base = if self.primary {
            theme::ACCENT
        } else {
            theme::PANEL_RAISED
        };
        let fill = self.state.surface(base);
        canvas.fill_rect(frame, fill);
        let edge = if self.state == State::Hover {
            Rgba::from_rgb(theme::FOCUS_RING)
        } else {
            BORDER
        };
        canvas.stroke_rect(frame, edge);
        let width = canvas.measure_text_sized(self.label, text::CAPTION_PX) as i32;
        let line = font_line(text::CAPTION_PX);
        let x = frame.origin.x.0 + (frame.size.width.0.saturating_sub(width)) / 2;
        let y = frame.origin.y.0 + (frame.size.height.0.saturating_sub(line)) / 2;
        canvas.draw_text_sized(
            Point {
                x: Pixels(x),
                y: Pixels(y),
            },
            self.label,
            TEXT,
            fill,
            text::CAPTION_PX,
        );
    }
}

/// The line box of [`crate::font::AaFont`] at `px` (ascent + descent + leading).
pub fn font_line(px: u8) -> i32 {
    // DejaVu metrics: ascent(px) = 12/13 px at 13, descent 3; the caption size
    // is one step down. Host tests tie these to the real font.
    let ascent = match px {
        0..=11 => 10,
        _ => 12,
    };
    let descent = if px <= 11 { 2 } else { 3 };
    ascent + descent + text::LEADING
}

/// Paint the client toolbar: header band, icon, title, optional right status
/// chip, and a one-pixel separator. Returns the band height (the body's top).
pub fn title_bar(
    canvas: &mut Canvas<'_>,
    bounds: Bounds<Pixels>,
    icon: Icon,
    title: &str,
    status: &str,
) -> i32 {
    let x0 = bounds.origin.x.0;
    let y0 = bounds.origin.y.0;
    let width = bounds.size.width.0;
    canvas.fill_rect(rect(x0, y0, width, HEADER_H), HEADER);
    paint_icon(
        canvas,
        Point {
            x: Pixels(x0 + PAD),
            y: Pixels(y0 + (HEADER_H - 10) / 2),
        },
        icon,
        TEXT,
    );
    let line = font_line(text::BODY_PX);
    let baseline = (HEADER_H - line) / 2 + 12;
    canvas.draw_text_sized(
        Point {
            x: Pixels(x0 + PAD + 12),
            y: Pixels(y0 + baseline - 12),
        },
        title,
        TEXT,
        HEADER,
        text::BODY_PX,
    );
    if !status.is_empty() {
        let width_status = canvas.measure_text_sized(status, text::CAPTION_PX) as i32;
        let chip_w = width_status + 2 * 6;
        let chip_h = 14;
        let chip_x = x0 + width - PAD - chip_w;
        let chip_y = y0 + (HEADER_H - chip_h) / 2;
        canvas.fill_rect(rect(chip_x, chip_y, chip_w, chip_h), RAISED);
        canvas.stroke_rect(rect(chip_x, chip_y, chip_w, chip_h), BORDER);
        canvas.draw_text_sized(
            Point {
                x: Pixels(chip_x + 6),
                y: Pixels(chip_y + (chip_h - font_line(text::CAPTION_PX)) / 2),
            },
            status,
            MUTED,
            RAISED,
            text::CAPTION_PX,
        );
    }
    canvas.fill_rect(rect(x0, y0 + HEADER_H - 1, width, 1), BORDER);
    HEADER_H
}

/// Paint the bottom status bar with a left and right label. Returns its top.
pub fn status_bar(canvas: &mut Canvas<'_>, bounds: Bounds<Pixels>, left: &str, right: &str) -> i32 {
    let x0 = bounds.origin.x.0;
    let width = bounds.size.width.0;
    let y = bounds.origin.y.0 + bounds.size.height.0 - BAR_H;
    canvas.fill_rect(rect(x0, y, width, BAR_H), RAISED);
    canvas.fill_rect(rect(x0, y, width, 1), BORDER);
    let line = font_line(text::CAPTION_PX);
    let ty = y + (BAR_H - line) / 2;
    canvas.draw_text_sized(
        Point {
            x: Pixels(x0 + PAD),
            y: Pixels(ty),
        },
        left,
        TEXT,
        RAISED,
        text::CAPTION_PX,
    );
    if !right.is_empty() {
        let width_right = canvas.measure_text_sized(right, text::CAPTION_PX) as i32;
        canvas.draw_text_sized(
            Point {
                x: Pixels(x0 + width - PAD - width_right),
                y: Pixels(ty),
            },
            right,
            MUTED,
            RAISED,
            text::CAPTION_PX,
        );
    }
    y
}

/// Paint the bottom input bar: raised band, sunken bordered field with an
/// accent prompt marker, and a primary send button.
pub fn input_bar(
    canvas: &mut Canvas<'_>,
    bounds: Bounds<Pixels>,
    prompt: &str,
    value: &str,
    send: State,
) {
    let x0 = bounds.origin.x.0;
    let width = bounds.size.width.0;
    let y = bounds.origin.y.0 + bounds.size.height.0 - BAR_H;
    canvas.fill_rect(rect(x0, y, width, BAR_H), RAISED);
    canvas.fill_rect(rect(x0, y, width, 1), BORDER);

    let field_y = y + (BAR_H - FIELD_H) / 2;
    let field_x = x0 + PAD;
    let field_w = (width - 2 * PAD - SEND_W - GAP).max(24);
    canvas.fill_rect(rect(field_x, field_y, field_w, FIELD_H), SUNKEN);
    canvas.stroke_rect(rect(field_x, field_y, field_w, FIELD_H), BORDER);
    // Accent prompt marker: a 2 px vertical bar inside the field's left edge.
    canvas.fill_rect(rect(field_x + 3, field_y + 3, 2, FIELD_H - 6), ACCENT);

    let text_y = field_y + (FIELD_H - font_line(text::BODY_PX)) / 2;
    let prompt_x = field_x + 9;
    let advance = canvas.draw_text_sized(
        Point {
            x: Pixels(prompt_x),
            y: Pixels(text_y),
        },
        prompt,
        MUTED,
        SUNKEN,
        text::BODY_PX,
    ) as i32;
    if !value.is_empty() {
        canvas.draw_text_sized(
            Point {
                x: Pixels(prompt_x + advance + GAP),
                y: Pixels(text_y),
            },
            value,
            TEXT,
            SUNKEN,
            text::BODY_PX,
        );
    }

    let button_x = x0 + width - PAD - SEND_W;
    let button_y = y + (BAR_H - FIELD_H) / 2;
    Button::new("send", send, true).paint(canvas, rect(button_x, button_y, SEND_W, FIELD_H));
}

/// A list row: an optional selection highlight band behind the caller's text.
pub fn list_row(canvas: &mut Canvas<'_>, frame: Rect<Pixels>, selected: bool) {
    if selected {
        canvas.fill_rect(frame, ROW);
        canvas.fill_rect(
            rect(frame.origin.x.0, frame.origin.y.0, 2, frame.size.height.0),
            Rgba::from_rgb(theme::FOCUS_RING),
        );
    }
}

/// A vertical scrollbar with a proportional thumb, drawn on `body`'s right
/// edge. `counter` is the count of visible scroll positions; `offset` is how
/// many positions the view is scrolled from the bottom.
pub fn scrollbar(
    canvas: &mut Canvas<'_>,
    body: Rect<Pixels>,
    total: usize,
    visible: usize,
    offset: usize,
) {
    if total == 0 || visible == 0 || total <= visible {
        return;
    }
    let x = body.right().0 - TRACK_W - 2;
    let y = body.origin.y.0 + 4;
    let track = body.size.height.0 - 8;
    if track <= 8 {
        return;
    }
    canvas.fill_rect(rect(x, y, TRACK_W, track), RAISED);
    let track_len = track as usize;
    let thumb = (track_len * visible / total).max(10).min(track_len);
    let max_offset = total - visible;
    let pos = (track_len - thumb)
        .saturating_mul(offset.min(max_offset))
        .checked_div(max_offset)
        .unwrap_or(0);
    canvas.fill_rect(rect(x, y + pos as i32, TRACK_W, thumb as i32), BORDER);
}
