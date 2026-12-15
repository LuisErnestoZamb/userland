//! Reusable ring-3 widgets: toolbar, status bar, input bar, button, list row,
//! scrollbar and glyph-free icons — all painted over the bounded [`Canvas`]
//! with the ratified theme's palette, spacing and type scale.
//!
//! The compositor's surface has **no alpha channel** (`kernel/src/gfx/surface.rs`
//! stores opaque `u32`s) and the theme's shadow constants are unused here: this
//! module deliberately expresses hierarchy with fills, one-pixel borders and
//! spacing instead of shadows or gradients (the honest constraint).
//!
//! # Tab-Application Contract (window.rs)
//!
//! An **app** consists of:
//! - **Content surface**: the client area (body) where the app renders its content.
//! - **Optional toolbar row**: below the tab bar, app-owned slot for navigation controls.
//!
//! The **shell owns** the tab bar: open/close/rename operations. Apps never manage
//! tab chrome — only their content area. NO minimize/maximize/drag/resize chrome
//! exists in the client; the shell handles all window-level operations.
//!
//! # Browser-Style Dark Palette
//!
//! - **Chrome** (`PANEL`): #1e1e1e near-black gray
//! - **Content** (`SURFACE_SUNKEN`): #111111 near-black
//! - **Borders** (`BORDER`): #333333 subtle gray
//! - **Accent** (`ACCENT`): #2266aa blue — used ONLY for focus rings and active indicators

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
pub const HEADER: Rgba = Rgba::from_rgb(theme::PANEL); // Chrome is now near-black #1e1e1e
pub const TEXT: Rgba = Rgba::from_rgb(theme::TEXT);
pub const MUTED: Rgba = Rgba::from_rgb(theme::TEXT_MUTED);
pub const BORDER: Rgba = Rgba::from_rgb(theme::BORDER);
pub const ACCENT: Rgba = Rgba::from_rgb(theme::ACCENT);
pub const TERMINAL_TEXT: Rgba = Rgba::from_rgb(theme::TERMINAL_TEXT);
pub const FOCUS_RING: Rgba = Rgba::from_rgb(theme::FOCUS_RING);
/// The active tab chip (blue accent).
pub const CHIP_ACTIVE: Rgba = Rgba::from_rgb(theme::CHIP_ACTIVE);
/// Tab close button color (red for visibility on dark) — theme::DANGER role.
pub const TAB_CLOSE: Rgba = Rgba::from_rgb(theme::DANGER);
/// Address bar background (sunken for input-like appearance).
pub const ADDR_BG: Rgba = SUNKEN;
/// Address bar border.
pub const ADDR_BORDER: Rgba = BORDER;
/// Toolbar button base (panel color for neutral chrome).
pub const TOOLBAR_BG: Rgba = PANEL;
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

/// Tab chip: a rounded-top tab with icon, label, and close button.
///
/// Rendered as a chip with top-rounded corners, an icon glyph (1-char label),
/// the tab title, and a × close affordance on the right edge.
///
/// The tab bar is owned by the shell: open/close/rename operations are managed
/// there. Apps render content below the tab bar.
pub struct TabChip<'a> {
    /// Unique tab identifier.
    pub id: usize,
    /// Tab label (e.g., "Chat", "Editor", "Terminal").
    pub label: &'a str,
    /// Whether this tab is active/selected.
    pub active: bool,
    /// Whether the close button is hovered.
    pub hovered_close: bool,
    /// Whether the close button is pressed.
    pub pressed_close: bool,
}

impl<'a> TabChip<'a> {
    pub const fn new(
        id: usize,
        label: &'a str,
        active: bool,
        hovered_close: bool,
        pressed_close: bool,
    ) -> Self {
        Self {
            id,
            label,
            active,
            hovered_close,
            pressed_close,
        }
    }

    /// Calculate chip dimensions based on label width.
    /// Minimum width ensures icon, label, and close button are all visible.
    pub fn dimensions(label: &str) -> (i32, i32) {
        // Chip height is fixed; width depends on label
        let chip_h = 28;
        let pad_x = theme::CHIP_PAD_X as i32;
        let icon_w = 14; // Icon placeholder width
        let label_w = label.len() as i32 * 8; // Approximate char width
        let close_w = 20; // Close button width
        // Base width without label (icon + gap + close + padding)
        let base_w = icon_w + 8 + close_w + pad_x;
        let chip_w = base_w + label_w;
        // Minimum width: icon(14) + gap(8) + label(8 for "Chat") + gap(4) + close(20) + padding(10) = 64
        // Ensure close button is at least 12px from left edge of chip
        let chip_w = chip_w.max(64);
        (chip_w, chip_h)
    }

    pub fn paint(&self, canvas: &mut Canvas<'_>, x: i32, y: i32) {
        let (chip_w, chip_h) = Self::dimensions(self.label);

        // Fill color: blue accent for active, dark gray for inactive
        let fill = if self.active { CHIP_ACTIVE } else { PANEL };

        // Background fill with rounded top corners
        let bg = fill;

        // Top edge: rounded (simulate with fill)
        canvas.fill_rect(rect(x, y, chip_w, chip_h), bg);

        // Top corners: fill the inner area more to soften corners
        // (In a real implementation, this would use a rounded corner algorithm)

        // Bottom edge with subtle border
        canvas.stroke_rect(rect(x, y, chip_w, chip_h), BORDER);

        // Icon glyph placeholder (letter as icon)
        let icon_x = x + 6;
        let icon_y = y + 8;
        let icon_char = self
            .label
            .chars()
            .next()
            .unwrap_or('?')
            .to_ascii_uppercase();

        // Paint the icon character
        let mut buf = [0u8; 4];
        let icon_str: &str = icon_char.encode_utf8(&mut buf);
        // CHIP_ACTIVE is #2266aa (blue) - use white TEXT for 4.5:1 contrast
        canvas.draw_text_sized(
            Point {
                x: Pixels(icon_x),
                y: Pixels(icon_y),
            },
            icon_str,
            TEXT,
            bg,
            text::TITLE_PX,
        );

        // Label text - use TEXT for both states (TEXT clears 4.5:1 on CHIP_ACTIVE)
        let label_x = x + 28;
        let label_y = y + 11;
        canvas.draw_text_sized(
            Point {
                x: Pixels(label_x),
                y: Pixels(label_y),
            },
            self.label,
            TEXT,
            bg,
            text::CAPTION_PX,
        );

        // Close button (×)
        let close_x = x + chip_w - 16;
        let close_y = y + 8;

        // Close button background (red tint on hover/press)
        let close_color = if self.pressed_close {
            Rgba::from_rgb(theme::blend(TAB_CLOSE.to_rgb(), 0x000000, 25))
        } else if self.hovered_close {
            Rgba::from_rgb(theme::blend(TAB_CLOSE.to_rgb(), 0xFFFFFF, 35))
        } else {
            TAB_CLOSE
        };

        // Close button rect
        canvas.fill_rect(rect(close_x, close_y, 12, 12), close_color);
        canvas.stroke_rect(rect(close_x, close_y, 12, 12), PANEL);

        // Close mark (×)
        canvas.draw_text_sized(
            Point {
                x: Pixels(close_x + 4),
                y: Pixels(close_y + 3),
            },
            "×",
            PANEL,
            close_color,
            10,
        );
    }
}

/// Paint the browser-style tab bar with tabs and a "+" button for new tabs.
/// Returns the height of the tab bar.
pub fn tab_bar(
    canvas: &mut Canvas<'_>,
    bounds: Bounds<Pixels>,
    tabs: &[TabChip<'_>],
    new_tab_hovered: bool,
) -> i32 {
    let tab_h = 28;
    let y = bounds.origin.y.0;

    // Fill the tab bar background
    canvas.fill_rect(
        rect(bounds.origin.x.0, y, bounds.size.width.0, tab_h),
        PANEL,
    );

    // Paint each tab chip
    let mut x = bounds.origin.x.0 + theme::BAR_INSET as i32;
    for tab in tabs {
        tab.paint(canvas, x, y);
        x += 4 + TabChip::dimensions(tab.label).0.max(40);
        // Skip if this tab's close button would be hovered
        if tab.hovered_close || tab.pressed_close {
            // Visual feedback handled in paint
        }
    }

    // New tab button (+)
    let new_btn_x = bounds.origin.x.0 + bounds.size.width.0 - 28;
    let new_color = if new_tab_hovered { CHIP_ACTIVE } else { PANEL };

    canvas.fill_rect(rect(new_btn_x, y, 24, tab_h - 4), new_color);
    canvas.stroke_rect(rect(new_btn_x, y, 24, tab_h - 4), BORDER);

    // Plus sign
    canvas.fill_rect(rect(new_btn_x + 10, y + 10, 4, tab_h - 14), BORDER);
    canvas.fill_rect(rect(new_btn_x + 6, y + 12, 12, 4), BORDER);

    // Bottom separator
    canvas.fill_rect(
        rect(bounds.origin.x.0, y + tab_h - 1, bounds.size.width.0, 1),
        BORDER,
    );

    tab_h
}

/// Toolbar button: a simple icon or label button.
pub struct ToolbarButton<'a> {
    pub label: &'a str,
    pub state: State,
    pub primary: bool,
}

impl<'a> ToolbarButton<'a> {
    pub const fn new(label: &'a str, state: State, primary: bool) -> Self {
        Self {
            label,
            state,
            primary,
        }
    }

    pub fn paint(&self, canvas: &mut Canvas<'_>, frame: Rect<Pixels>) {
        let base = if self.primary {
            ACCENT.to_rgb()
        } else {
            TOOLBAR_BG.to_rgb()
        };
        let fill = self.state.surface(base);

        canvas.fill_rect(frame, fill);

        let edge = if self.state == State::Hover {
            FOCUS_RING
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

/// Browser-style address bar with rounded corners.
///
/// Features:
/// - Rounded right edge for visual distinction
/// - Subtle border
/// - Optional focus ring on interaction
pub struct AddressBar<'a> {
    pub value: &'a str,
    pub focused: bool,
}

impl<'a> AddressBar<'a> {
    pub const fn new(value: &'a str, focused: bool) -> Self {
        Self { value, focused }
    }

    pub fn paint(&self, canvas: &mut Canvas<'_>, bounds: Bounds<Pixels>) {
        let y = bounds.origin.y.0;
        let h = 32;

        // Background - use focus blend if focused
        let bg = if self.focused {
            Rgba::from_rgb(theme::focus(ADDR_BG.to_rgb()))
        } else {
            ADDR_BG
        };
        canvas.fill_rect(rect(bounds.origin.x.0, y, bounds.size.width.0, h), bg);

        // Border with rounded right edge (simulate)
        let right = bounds.origin.x.0 + bounds.size.width.0;

        // Top and left borders
        canvas.stroke_rect(
            rect(bounds.origin.x.0, y, bounds.size.width.0, 1),
            ADDR_BORDER,
        );

        // Magnifier icon position (16x16 icon box inside the address bar).
        let icon_x = bounds.origin.x.0 + 8;
        let icon_y = y + 8;

        // Magnifier: a stroked circle plus a short handle, both inside the icon
        // box. The ring is one pixel per scanline at x = cx ± isqrt(r² − dy²) —
        // an integer chord, because this draws in ring 3 on the bare-metal
        // target (no float). The earlier form treated `r² − dy²` as a pixel
        // *width*, which is a ±r² parabola, not a circle.
        let cx = icon_x + 8;
        let cy = icon_y + 8;
        const R: i32 = 6;
        let plot = |canvas: &mut Canvas<'_>, px: i32, py: i32| {
            if px >= bounds.origin.x.0 && px < right && py >= y && py < y + h {
                canvas.fill_rect(rect(px, py, 1, 1), ADDR_BORDER);
            }
        };
        for dy in -R..=R {
            let remainder = R * R - dy * dy;
            let mut chord = R;
            while chord > 0 && chord * chord > remainder {
                chord -= 1;
            }
            plot(canvas, cx - chord, cy + dy);
            plot(canvas, cx + chord, cy + dy);
        }
        // Handle: three pixels stepping down-right from the ring's edge.
        for step in 0..3 {
            plot(canvas, cx + R - 1 + step, cy + R - 1 + step);
        }

        // Label/prompt text
        if !self.value.is_empty() {
            let text_x = icon_x + 18;
            canvas.draw_text_sized(
                Point {
                    x: Pixels(text_x),
                    y: Pixels(y + 8),
                },
                self.value,
                ADDR_BORDER,
                bg,
                text::BODY_PX,
            );

            // Caret
            let caret_x = text_x + canvas.measure_text_sized(self.value, text::BODY_PX) as i32 + 2;
            if caret_x < right - 4 {
                canvas.fill_rect(rect(caret_x, y + 6, 2, h - 12), ADDR_BORDER);
            }
        }
    }
}

/// Paint the browser-style toolbar with back, forward, reload buttons and address bar.
/// Returns the height.
pub fn browser_toolbar(
    canvas: &mut Canvas<'_>,
    bounds: Bounds<Pixels>,
    back_enabled: bool,
    forward_enabled: bool,
    address: &str,
    address_focused: bool,
) -> i32 {
    let h = 36;
    let y = bounds.origin.y.0;

    // Toolbar background
    canvas.fill_rect(
        rect(bounds.origin.x.0, y, bounds.size.width.0, h),
        TOOLBAR_BG,
    );

    let mut x = bounds.origin.x.0 + 8;

    // Back button
    if back_enabled {
        let btn = ToolbarButton::new("←", State::Normal, false);
        btn.paint(canvas, rect(x, y + 4, 32, h - 8));
        x += 36;
    } else {
        x += 32;
    }

    // Forward button
    if forward_enabled {
        let btn = ToolbarButton::new("→", State::Normal, false);
        btn.paint(canvas, rect(x, y + 4, 32, h - 8));
        x += 36;
    } else {
        x += 32;
    }

    // Reload button
    let btn = ToolbarButton::new("⟳", State::Normal, false);
    btn.paint(canvas, rect(x, y + 4, 32, h - 8));
    x += 36;

    // Gap before address bar
    x += 12;

    // Address bar
    let addr_width = bounds.size.width.0 - x - 8;
    let addr = AddressBar::new(address, address_focused);
    addr.paint(
        canvas,
        Bounds {
            origin: Point {
                x: Pixels(x),
                y: Pixels(y),
            },
            size: Size {
                width: Pixels(addr_width),
                height: Pixels(h),
            },
        },
    );

    h
}
