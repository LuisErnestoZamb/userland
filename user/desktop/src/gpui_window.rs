//! G3 / UAL-10: additive GPUI window proof for the desktop.
//! G4: editor tab renders through the GPUI API in this same client area.
//! G5: chat and terminal tabs render through the GPUI API too.
//!
//! Opens a 200x150 GPUI-shaped window at (660, 420) below the console band,
//! paints the packet §10 fixed scene, presents it, and keeps it live so the
//! desktoptest PPM screendump can assert the four screen pixels. The text
//! tabs and their VGA cell assertions are untouched (additive). On refusal
//! a loud serial diagnostic names the errno; never a silent skip.

use mmpolicy::theme;
use user_gpui::{
    Bounds, Canvas, Element, ElementId, PaintContext, Pixels, Point, Rect, Rgba, Size, Window, px,
};
use userlib as sys;

const WIDTH: i32 = 200;
const HEIGHT: i32 = 150;
const WINDOW_X: i32 = 660;
const WINDOW_Y: i32 = 420;
const TITLE: &str = "gpui";

// Window frame geometry (borrowed from kernel's mmpolicy::WINDOW_BORDER and TITLE_HEIGHT)
// Frame = border (2px) + client + border (2px) + title (28px)
#[allow(dead_code)] // Public API for window geometry queries
pub const FRAME_LEFT: i32 = WINDOW_X;
#[allow(dead_code)]
pub const FRAME_TOP: i32 = WINDOW_Y;
#[allow(dead_code)]
pub const FRAME_WIDTH: i32 = WIDTH + 4; // 200 + 2*2 border
#[allow(dead_code)]
pub const FRAME_HEIGHT: i32 = HEIGHT + 32; // 150 + 2*2 border + 28 title
pub const BORDER: i32 = 2;
pub const TITLE_HEIGHT: i32 = 28;

// Client rect: frame inset by border, then title area removed
pub const CLIENT_X: i32 = WINDOW_X + BORDER;
pub const CLIENT_Y: i32 = WINDOW_Y + BORDER + TITLE_HEIGHT;
pub const CLIENT_WIDTH: i32 = WIDTH;
pub const CLIENT_HEIGHT: i32 = HEIGHT;

/// Check if screen coordinates (x, y) are inside the GPUI window's client rect.
pub const fn client_contains(x: i32, y: i32) -> bool {
    x >= CLIENT_X && x < CLIENT_X + CLIENT_WIDTH && y >= CLIENT_Y && y < CLIENT_Y + CLIENT_HEIGHT
}

// The paint roles are the theme's — no local palette. The client background is
// the chrome surface, text is the theme's primary text role. The G3 fixed scene
// uses PANEL_RAISED for its panel (not ACCENT) to avoid a one-frame blue flash
// before the first tab repaint overwrites it. `Rgba::from_rgb` is const, so
// these stay compile-time constants like the literals they replace.
const BG: Rgba = Rgba::from_rgb(theme::PANEL);
const FG: Rgba = Rgba::from_rgb(theme::TEXT);
const ACCENT: Rgba = Rgba::from_rgb(theme::ACCENT);
const PANEL_RAISED: Rgba = Rgba::from_rgb(theme::PANEL_RAISED);

/// The packet §10 scene: whole-client background, a 184x40 accent panel at
/// (8, 8), and the text run "GPUI" at (12, 56) scale 1 (fg on bg).
struct GpuiScene;

impl Element for GpuiScene {
    fn id(&self) -> ElementId {
        ElementId::Named("gpui-scene")
    }

    fn paint(&self, cx: &mut PaintContext<'_>, bounds: Bounds<Pixels>) {
        let canvas: &mut Canvas<'_> = cx.canvas_mut();
        canvas.fill_rect(bounds, BG);
        canvas.fill_rect(
            Rect {
                origin: Point { x: px(8), y: px(8) },
                size: Size {
                    width: px(184),
                    height: px(40),
                },
            },
            PANEL_RAISED,
        );
        let _advance = canvas.draw_text(
            Point {
                x: px(12),
                y: px(56),
            },
            "GPUI",
            FG,
            BG,
            1,
        );
    }
}

/// G4: editor content rendered through the GPUI API in the same client area.
struct EditorScene;

impl Element for EditorScene {
    fn id(&self) -> ElementId {
        ElementId::Named("gpui-editor")
    }

    fn paint(&self, cx: &mut PaintContext<'_>, bounds: Bounds<Pixels>) {
        crate::editor::paint_gpui(cx.canvas_mut(), bounds);
    }
}

/// G5: chat content rendered through the GPUI API.
struct ChatScene;
impl Element for ChatScene {
    fn id(&self) -> ElementId {
        ElementId::Named("gpui-chat")
    }
    fn paint(&self, cx: &mut PaintContext<'_>, bounds: Bounds<Pixels>) {
        crate::chat::paint_gpui(cx.canvas_mut(), bounds);
    }
}

/// G5: terminal content rendered through the GPUI API.
struct TerminalScene;
impl Element for TerminalScene {
    fn id(&self) -> ElementId {
        ElementId::Named("gpui-terminal")
    }
    fn paint(&self, cx: &mut PaintContext<'_>, bounds: Bounds<Pixels>) {
        crate::terminal::paint_gpui(cx.canvas_mut(), bounds);
    }
}

/// G5: drivers tab content rendered through the GPUI API.
struct DriversScene;
impl Element for DriversScene {
    fn id(&self) -> ElementId {
        ElementId::Named("gpui-drivers")
    }
    fn paint(&self, cx: &mut PaintContext<'_>, bounds: Bounds<Pixels>) {
        crate::drivers::paint_gpui(cx.canvas_mut(), bounds);
    }
}

fn write_u64_dec(mut value: u64) {
    let mut buf = [b'0'; 20];
    let mut index = buf.len();
    if value == 0 {
        index -= 1;
        buf[index] = b'0';
    } else {
        while value != 0 {
            index -= 1;
            buf[index] = b'0' + (value % 10) as u8;
            value /= 10;
        }
    }
    let _ = sys::write(2, &buf[index..]);
}

fn write_i64(value: i64) {
    if value < 0 {
        let _ = sys::write(2, b"-");
        // i64::MIN magnitude as u64 is 2^63.
        let magnitude = (value as i128).unsigned_abs() as u64;
        write_u64_dec(magnitude);
    } else {
        write_u64_dec(value as u64);
    }
}

fn log_refusal(prefix: &[u8], errno: i64) {
    sys::write_str("gpui: window refused: ");
    let _ = sys::write(2, prefix);
    sys::write_str(" errno=");
    write_i64(errno);
    sys::write_str("\n");
}

fn draw_and_present(window: &mut Window, root: &dyn Element, label: &[u8]) -> bool {
    if let Err(err) = window.draw(root) {
        match err {
            user_gpui::WindowError::Refused(errno) => log_refusal(label, errno),
            _ => {
                sys::write_str("gpui: window refused: draw\n");
            }
        }
        return false;
    }
    if let Err(err) = window.present() {
        match err {
            user_gpui::WindowError::Refused(errno) => log_refusal(label, errno),
            _ => {
                sys::write_str("gpui: window refused: present\n");
            }
        }
        return false;
    }
    true
}

/// Open, paint, and present the G3 GPUI scene window. The window is kept
/// live (not closed) so the pixels remain on screen for the screendump.
/// Returns the live window on success; on refusal it logs a loud diagnostic
/// and returns `None` (the desktop continues — the pixel assertions fail
/// loudly as detection, this line is the diagnosis).
pub fn present() -> Option<Window> {
    let mut window = match Window::open(
        px(WINDOW_X),
        px(WINDOW_Y),
        Size {
            width: px(WIDTH),
            height: px(HEIGHT),
        },
        TITLE,
    ) {
        Ok(window) => window,
        Err(user_gpui::WindowError::Refused(errno)) => {
            log_refusal(b"open", errno);
            return None;
        }
        Err(user_gpui::WindowError::BadGeometry) => {
            sys::write_str("gpui: window refused: bad-geometry\n");
            return None;
        }
        Err(user_gpui::WindowError::BadTitle) => {
            sys::write_str("gpui: window refused: bad-title\n");
            return None;
        }
        Err(_) => {
            sys::write_str("gpui: window refused: unknown\n");
            return None;
        }
    };

    if !draw_and_present(&mut window, &GpuiScene, b"present") {
        let _ = window.close();
        return None;
    }
    // Keep the existing B4 window marker so desktoptest's serial gate stays
    // satisfiable; the G3 proof itself is the PPM screendump (packet §10).
    sys::write_str("DESKTOP_WINDOW_OK\n");
    Some(window)
}

/// G4: repaint the live window with editor content (GPUI API in client area).
pub fn paint_editor(window: &mut Window) {
    let _ = draw_and_present(window, &EditorScene, b"editor");
}

/// G5: repaint the live window with chat content.
pub fn paint_chat(window: &mut Window) {
    let _ = draw_and_present(window, &ChatScene, b"chat");
}

/// G5: repaint the live window with terminal content.
pub fn paint_terminal(window: &mut Window) {
    let _ = draw_and_present(window, &TerminalScene, b"terminal");
}

/// G5: repaint the live window with drivers tab content.
pub fn paint_drivers(window: &mut Window) {
    let _ = draw_and_present(window, &DriversScene, b"drivers");
}

/// G4: repaint the live window with the fixed G3 §10 scene.
#[allow(dead_code)]
pub fn paint_fixed(window: &mut Window) {
    let _ = draw_and_present(window, &GpuiScene, b"fixed");
}
