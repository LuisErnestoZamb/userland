//! Full-screen GPUI content area under the presenter's tab strip.
//! The presenter owns the tab strip (y=0..35); this module provides a
//! full-width, full-height client area at y=CHROME_HEIGHT..framebuffer_height
//! for Chat, Editor, and Terminal tabs. Drivers tab renders directly in the
//! presenter (no GPUI window).

use mmpolicy::theme;
use user_gpui::{
    Bounds, Canvas, Element, ElementId, PaintContext, Pixels, Point, Rect, Rgba, Size, Window, px,
};
use userlib as sys;

/// The GPUI content area is full-framebuffer width, starting below the tab strip.
/// These constants are set at runtime in `init()` based on actual framebuffer geometry.
static mut CONTENT_X: i32 = 0;
static mut CONTENT_Y: i32 = 0;
static mut CONTENT_WIDTH: i32 = 0;
static mut CONTENT_HEIGHT: i32 = 0;
static mut INITIALIZED: bool = false;

/// Initialize the content area geometry. Must be called after presenter::init().
pub fn init(content_x: i32, content_y: i32, content_width: i32, content_height: i32) {
    unsafe {
        CONTENT_X = content_x;
        CONTENT_Y = content_y;
        CONTENT_WIDTH = content_width;
        CONTENT_HEIGHT = content_height;
        INITIALIZED = true;
    }
}

/// Get the content area origin (top-left in framebuffer coordinates).
pub fn content_origin() -> (i32, i32) {
    unsafe { (CONTENT_X, CONTENT_Y) }
}

/// Get the content area size.
pub fn content_size() -> (i32, i32) {
    unsafe { (CONTENT_WIDTH, CONTENT_HEIGHT) }
}

/// Check if screen coordinates (x, y) are inside the GPUI content area.
pub fn client_contains(x: i32, y: i32) -> bool {
    unsafe {
        if !INITIALIZED {
            return false;
        }
        x >= CONTENT_X
            && x < CONTENT_X + CONTENT_WIDTH
            && y >= CONTENT_Y
            && y < CONTENT_Y + CONTENT_HEIGHT
    }
}

// Window frame geometry (no window frame - content area is borderless)
pub const BORDER: i32 = 0;
pub const TITLE_HEIGHT: i32 = 0;

/// Frame geometry for compatibility with existing tests (all zero - no frame).
#[allow(dead_code)]
pub const FRAME_LEFT: i32 = 0;
#[allow(dead_code)]
pub const FRAME_TOP: i32 = 0;
#[allow(dead_code)]
pub const FRAME_WIDTH: i32 = 0;
#[allow(dead_code)]
pub const FRAME_HEIGHT: i32 = 0;

// Client rect = content area (no border, no title)
pub const CLIENT_X: i32 = 0;
pub const CLIENT_Y: i32 = 0;
pub const CLIENT_WIDTH: i32 = 0;
pub const CLIENT_HEIGHT: i32 = 0;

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

/// Open a full-screen GPUI window for the content area (below tab strip).
/// Returns the live window on success; on refusal it logs a loud diagnostic
/// and returns `None`.
pub fn present() -> Option<Window> {
    let (content_x, content_y) = content_origin();
    let (content_width, content_height) = content_size();

    if content_width <= 0 || content_height <= 0 {
        sys::write_str("gpui: content area not initialized\n");
        return None;
    }

    let mut window = match Window::open(
        px(content_x),
        px(content_y),
        Size {
            width: px(content_width),
            height: px(content_height),
        },
        "", // No title - borderless content area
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

    // Paint initial content (Chat scene as default)
    if !draw_and_present(&mut window, &ChatScene, b"present") {
        let _ = window.close();
        return None;
    }
    sys::write_str("DESKTOP_WINDOW_OK\n");
    Some(window)
}

/// Repaint the live window with editor content (GPUI API in client area).
pub fn paint_editor(window: &mut Window) {
    let _ = draw_and_present(window, &EditorScene, b"editor");
}

/// Repaint the live window with chat content.
pub fn paint_chat(window: &mut Window) {
    let _ = draw_and_present(window, &ChatScene, b"chat");
}

/// Repaint the live window with terminal content.
pub fn paint_terminal(window: &mut Window) {
    let _ = draw_and_present(window, &TerminalScene, b"terminal");
}

/// Drivers tab no longer uses GPUI - renders directly in presenter.
/// This function is kept for compatibility but does nothing.
pub fn paint_drivers(_window: &mut Window) {
    // Drivers content is rendered by presenter::present_drivers_content()
}

/// Repaint the live window with the fixed G3 §10 scene.
#[allow(dead_code)]
pub fn paint_fixed(window: &mut Window) {
    let _ = draw_and_present(window, &GpuiScene, b"fixed");
}
