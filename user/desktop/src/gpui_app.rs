//! GPUI application: owns the entire desktop UI including chrome (tab strip,
//! toolbar row) and all tab content (Drivers, Chat, Editor, Terminal).
//!
//! This replaces the old presenter.rs cell-grid painter. The GPUI window is
//! the single compositor window covering the full client area. All rendering
//! goes through the GPUI widget toolkit with the ratified mmpolicy theme.

use user_gpui::tab_strip::{self, Hit, Layout, Menu, Tab, TabIcon};
use user_gpui::{
    Bounds, Canvas, Element, ElementId, PaintContext, Pixels, Size, Window, WindowError, px,
};
use userlib as sys;

use crate::chat;
use crate::drivers;
use crate::editor;
use crate::terminal;

/// GPUI window frame geometry (from mmpolicy).
/// For empty-title (chromeless) windows: no title bar, only 2px border.
/// For titled windows: 2px border + 22px title bar.
const WINDOW_BORDER: i32 = 2;
const WINDOW_TITLE_HEIGHT: i32 = 22;

/// Frame top inset depends on title presence:
/// - Chromeless (empty title): only border = 2px
/// - Titled window: border + title = 24px
/// The desktop is chromeless (empty title), so its client starts at y=2.
const CLIENT_INSET_Y_CHROMELESS: i32 = WINDOW_BORDER; // 2
const CLIENT_INSET_Y_TITLED: i32 = WINDOW_BORDER + WINDOW_TITLE_HEIGHT; // 24

/// Framebuffer coordinate inset to client area.
/// The desktop is chromeless (empty title), so client area starts at y=2 (not 24).
/// The client width is fb_w - 4 (full width minus 2px borders on each side).
/// The client height is fb_h - 4 (full height minus 2px borders on top and bottom).
const CLIENT_INSET_X: i32 = WINDOW_BORDER; // 2
const CLIENT_INSET_Y: i32 = CLIENT_INSET_Y_CHROMELESS; // 2 (chromeless window)

/// Toolbar row content.
const STATUS_DRIVER_LABEL: &str = "Drivers: ";
const STATUS_QUIT_HINT: &str = "Quit (Esc)";

const TAB_COUNT: usize = 4;
/// Titles and icons, by tab index.
const TABS: [Tab<'static>; TAB_COUNT] = [
    Tab {
        title: "Drivers",
        icon: TabIcon::Chip,
    },
    Tab {
        title: "Chat",
        icon: TabIcon::Chat,
    },
    Tab {
        title: "Editor",
        icon: TabIcon::Document,
    },
    Tab {
        title: "Terminal",
        icon: TabIcon::Terminal,
    },
];

/// Active tab index (0=Drivers, 1=Chat, 2=Editor, 3=Terminal).
static mut ACTIVE_TAB: usize = 0;
static mut CLOSED_TABS: [bool; TAB_COUNT] = [false; TAB_COUNT];
static mut LAUNCHER_OPEN: bool = false;
static mut LAUNCHER_SELECTION: usize = 0;

/// Last pointer position in client coordinates; outside until the first event.
static mut POINTER: (i32, i32) = (-1, -1);
/// The hover the strip on screen was painted with.
static mut PAINTED_HOVER: Option<Hit> = None;

/// GPUI window and geometry state.
static mut GPUI_WINDOW: Option<Window> = None;
/// One failed window attempt leaks its surface (the ABI has no surface destroy,
/// only unmap, and the slot stays charged); never retry in a loop.
static mut WINDOW_FAILED: bool = false;
/// The ring-3 marker contract: print once, after the first successful present.
static mut WINDOW_MARKER_PRINTED: bool = false;
static mut FB_WIDTH: i32 = 0;
static mut FB_HEIGHT: i32 = 0;
static mut CONTENT_X: i32 = 0;
static mut CONTENT_Y: i32 = 0;
static mut CONTENT_WIDTH: i32 = 0;
static mut CONTENT_HEIGHT: i32 = 0;
static mut INITIALIZED: bool = false;

/// The strip's geometry for the current tabs: the painter and the hit test
/// both start here.
fn strip_layout() -> Layout<TAB_COUNT> {
    Layout::new(client_size().width.0, &get_closed_tabs())
}

fn client_size() -> Size<Pixels> {
    unsafe {
        Size {
            width: px(FB_WIDTH - 2 * CLIENT_INSET_X),
            height: px(FB_HEIGHT - 2 * WINDOW_BORDER),
        }
    }
}

/// Framebuffer to client coordinates. The frame's rows above the client count
/// as its first row: a pointer pushed against the top edge is on the strip.
const fn to_client(x: i32, y: i32) -> (i32, i32) {
    let y = y - CLIENT_INSET_Y;
    (x - CLIENT_INSET_X, if y < 0 { 0 } else { y })
}

/// What the pointer is over on the strip.
fn current_hover() -> Option<Hit> {
    let (x, y) = unsafe { POINTER };
    strip_layout().hit(x, y)
}

/// Initialize the GPUI application with framebuffer geometry.
/// Returns the framebuffer width and height.
pub fn init() -> (i32, i32) {
    // Probe framebuffer geometry using the same logic as presenter.rs
    let (framebuffer_width, framebuffer_height) = framebuffer_geometry();

    // Whole-panel mode: the kernel disabled the text mirror (fb::disable_mirror),
    // so fb::console_band_rows() returns None. The GPUI window covers the
    // entire framebuffer at (0,0). The window is CHROMELESS (empty title),
    // so only 2px borders remain. The client area is (fb_w - 4) x (fb_h - 4),
    // starting at framebuffer (2, 2). No title bar means no title text
    // appears in the compositor frame.
    // Window client dimensions: (fb_w - 4, fb_h - 4) so outer frame = fb.
    let _content_x = 0;
    let _content_y = 0;
    let _content_width = framebuffer_width - 4;
    let _content_height = framebuffer_height - 4;
    // Client area origin in framebuffer coordinates (after 2px border)
    let client_x = CLIENT_INSET_X; // 2
    let client_y = CLIENT_INSET_Y; // 2 (chromeless window, no title bar)
    let client_width = framebuffer_width - 4;
    let client_height = framebuffer_height - 4;

    unsafe {
        *core::ptr::addr_of_mut!(FB_WIDTH) = framebuffer_width;
        *core::ptr::addr_of_mut!(FB_HEIGHT) = framebuffer_height;
        *core::ptr::addr_of_mut!(CONTENT_X) = client_x;
        *core::ptr::addr_of_mut!(CONTENT_Y) = client_y;
        *core::ptr::addr_of_mut!(CONTENT_WIDTH) = client_width;
        *core::ptr::addr_of_mut!(CONTENT_HEIGHT) = client_height;
    }

    (framebuffer_width, framebuffer_height)
}

/// Initialize framebuffer size for pointer clamping.
pub fn init_framebuffer_size(fb_width: i32, fb_height: i32) {
    unsafe {
        *core::ptr::addr_of_mut!(FB_WIDTH) = fb_width;
        *core::ptr::addr_of_mut!(FB_HEIGHT) = fb_height;
    }
}

fn framebuffer_geometry() -> (i32, i32) {
    // First, try to get the real framebuffer size from the kernel via the new syscall.
    let fb_size = sys::gfx_framebuffer_size();
    if fb_size >= 0 {
        let width = (fb_size >> 32) as i32;
        let height = (fb_size & 0xFFFFFFFF) as i32;
        sys::write_str("gpui: fb ");
        write_i64(width as i64);
        sys::write_str("x");
        write_i64(height as i64);
        sys::write_str(" from kernel\n");
        return (width, height);
    }

    // Fallback: probe candidate framebuffer sizes by creating full-size surfaces.
    sys::write_str("gpui: fb size syscall failed, probing...\n");
    let width = if probe_reaches(1280, 800) {
        1280
    } else if probe_reaches(1024, 768) {
        1024
    } else {
        864
    };
    let height = if width == 1280 {
        800
    } else if width == 1024 {
        768
    } else {
        600
    };
    (width, height)
}

fn probe_reaches(width: i32, height: i32) -> bool {
    // Probe with a full candidate surface size.
    let surface = sys::gfx_surface_create(width as u64, height as u64);
    if surface <= 0 {
        return false;
    }
    let mapped = sys::gfx_surface_map(surface);
    let ok = mapped > 0 && (mapped as u64) % 4096 == 0;
    let _ = sys::gfx_surface_unmap(surface);
    ok
}

/// Get the GPUI window, creating it if needed.
fn get_or_create_window() -> Option<&'static mut Window> {
    unsafe {
        let gpui_window_ptr = core::ptr::addr_of_mut!(GPUI_WINDOW);
        if *core::ptr::addr_of!(WINDOW_FAILED) {
            return None;
        }
        if (*gpui_window_ptr).is_none() {
            // Window frame origin is (0,0) to cover the full framebuffer.
            // The desktop is CHROMELESS (empty title), so only 2px borders.
            // Client size is (fb_w - 4, fb_h - 4), outer frame = fb.
            let frame_x = 0;
            let frame_y = 0;
            let client_width = FB_WIDTH - 4;
            let client_height = FB_HEIGHT - 4;

            if client_width <= 0 || client_height <= 0 {
                *core::ptr::addr_of_mut!(WINDOW_FAILED) = true;
                return None;
            }

            match Window::open(
                px(frame_x),
                px(frame_y),
                Size {
                    width: px(client_width),
                    height: px(client_height),
                },
                "", // No title - borderless full-screen window
            ) {
                Ok(window) => {
                    *gpui_window_ptr = Some(window);
                    INITIALIZED = true;
                }
                Err(WindowError::Refused(errno)) => {
                    sys::write_str("gpui: window refused: open errno=");
                    write_i64(errno);
                    sys::write_str("\n");
                    *core::ptr::addr_of_mut!(WINDOW_FAILED) = true;
                    return None;
                }
                Err(WindowError::BadGeometry) => {
                    sys::write_str("gpui: window refused: bad-geometry\n");
                    *core::ptr::addr_of_mut!(WINDOW_FAILED) = true;
                    return None;
                }
                Err(WindowError::BadTitle) => {
                    sys::write_str("gpui: window refused: bad-title\n");
                    *core::ptr::addr_of_mut!(WINDOW_FAILED) = true;
                    return None;
                }
                Err(_) => {
                    sys::write_str("gpui: window refused: unknown\n");
                    *core::ptr::addr_of_mut!(WINDOW_FAILED) = true;
                    return None;
                }
            }
        }
        (*gpui_window_ptr).as_mut()
    }
}

/// Repaint and present the whole desktop.
pub fn present() {
    present_root(&DesktopRoot { whole: true });
}

/// Repaint only the tab strip and, when it is open, the launcher's rows. A
/// hover changes nothing else, so toolbar and content are left alone.
pub fn present_chrome() {
    present_root(&DesktopRoot { whole: false });
}

fn present_root(root: &DesktopRoot) {
    let Some(window) = get_or_create_window() else {
        return;
    };

    if let Err(err) = window.draw(root) {
        match err {
            WindowError::Refused(errno) => {
                sys::write_str("gpui: window refused: draw errno=");
                write_i64(errno);
                sys::write_str("\n");
            }
            _ => {
                sys::write_str("gpui: window refused: draw\n");
            }
        }
        return;
    }

    if let Err(err) = window.present() {
        match err {
            WindowError::Refused(errno) => {
                sys::write_str("gpui: window refused: present errno=");
                write_i64(errno);
                sys::write_str("\n");
            }
            _ => {
                sys::write_str("gpui: window refused: present\n");
            }
        }
        return;
    }
    if !unsafe { WINDOW_MARKER_PRINTED } {
        unsafe { WINDOW_MARKER_PRINTED = true };
        sys::write_str("DESKTOP_WINDOW_OK\n");
    }
}

/// Root element of the desktop: tab strip, toolbar row, content panel and the
/// launcher menu. `whole` is false for a hover repaint (see
/// [`present_chrome`]).
struct DesktopRoot {
    whole: bool,
}

impl Element for DesktopRoot {
    fn id(&self) -> ElementId {
        ElementId::Named("desktop-root")
    }

    fn paint(&self, cx: &mut PaintContext<'_>, _bounds: Bounds<Pixels>) {
        let canvas = cx.canvas_mut();
        let layout = strip_layout();
        let hover = current_hover();
        let active = get_active_tab();
        let menu_open = get_launcher_open();

        tab_strip::paint(canvas, &layout, &TABS, active, hover, menu_open);
        unsafe { PAINTED_HOVER = hover };

        if self.whole {
            paint_status(canvas);
            paint_tab_content(canvas, tab_strip::content(canvas.size()), active);
            tab_strip::frame_content(canvas);
        }
        if menu_open {
            let menu = Menu::new(canvas.size().width.0, &layout);
            if self.whole {
                tab_strip::paint_menu_panel(canvas, &menu);
            }
            let selected = get_launcher_selection();
            tab_strip::paint_menu_rows(canvas, &menu, &TABS, &get_closed_tabs(), selected);
        }
    }
}

/// The toolbar row: driver count at the left, the quit key at the right.
fn paint_status(canvas: &mut Canvas<'_>) {
    let mut digits = [0u8; 20];
    let mut len = 0;
    let count = drivers::get_count();
    let _ = crate::util::append_u64(&mut digits, &mut len, count);
    let count = core::str::from_utf8(&digits[..len]).unwrap_or("?");
    tab_strip::paint_toolbar(canvas, STATUS_DRIVER_LABEL, count, STATUS_QUIT_HINT);
}

/// Paint the active tab content.
fn paint_tab_content(canvas: &mut Canvas<'_>, bounds: Bounds<Pixels>, active_tab: usize) {
    match active_tab {
        0 => drivers::paint_gpui(canvas, bounds),
        1 => chat::paint_gpui(canvas, bounds),
        2 => editor::paint_gpui(canvas, bounds),
        3 => terminal::paint_gpui(canvas, bounds),
        _ => {}
    }
}

/// Set the active tab.
pub fn set_active_tab(tab: usize) {
    unsafe {
        ACTIVE_TAB = tab.min(TAB_COUNT - 1);
    }
}

/// Get the active tab.
pub fn get_active_tab() -> usize {
    unsafe { ACTIVE_TAB }
}

/// Set closed tabs state.
pub fn set_closed_tabs(closed: [bool; TAB_COUNT]) {
    unsafe {
        CLOSED_TABS = closed;
    }
}

/// Get closed tabs state.
pub fn get_closed_tabs() -> [bool; TAB_COUNT] {
    unsafe { CLOSED_TABS }
}

/// Set launcher open state.
pub fn set_launcher_open(open: bool) {
    unsafe {
        LAUNCHER_OPEN = open;
    }
}

/// Get launcher open state.
pub fn get_launcher_open() -> bool {
    unsafe { LAUNCHER_OPEN }
}

/// Set launcher selection.
pub fn set_launcher_selection(sel: usize) {
    unsafe {
        LAUNCHER_SELECTION = sel;
    }
}

/// Get launcher selection.
pub fn get_launcher_selection() -> usize {
    unsafe { *core::ptr::addr_of!(LAUNCHER_SELECTION) }
}

/// Check if coordinates are inside the GPUI window client area.
/// Input coordinates are in framebuffer space. The client area is inset by
/// the window frame (2px on every side; the desktop has no title bar).
pub fn client_contains(x: i32, y: i32) -> bool {
    unsafe {
        if !*core::ptr::addr_of!(INITIALIZED) {
            return false;
        }
        let fb_w = *core::ptr::addr_of!(FB_WIDTH);
        let fb_h = *core::ptr::addr_of!(FB_HEIGHT);
        x >= CLIENT_INSET_X
            && x < fb_w - CLIENT_INSET_X
            && y >= CLIENT_INSET_Y
            && y < fb_h - CLIENT_INSET_X
    }
}

/// Hit-test the tab strip at framebuffer coordinates.
pub fn hit_test_chrome(x: i32, y: i32) -> Option<Hit> {
    let (x, y) = to_client(x, y);
    strip_layout().hit(x, y)
}

/// Remember where the pointer is. Returns true when what it hovers on the
/// strip differs from what is painted, i.e. when [`present_chrome`] is due;
/// moving within one tab repaints nothing.
pub fn move_pointer(x: i32, y: i32) -> bool {
    unsafe {
        POINTER = to_client(x, y);
        current_hover() != PAINTED_HOVER
    }
}

/// Whether the pointer is over the GPUI window (edge-triggered, serial marker
/// for the desktoptest lane).
static mut POINTER_HOVERED: bool = false;

/// Update GPUI pointer hover state.
/// Returns true if hover state changed.
pub fn update_pointer_hover(x: i32, y: i32) -> bool {
    let hovered = client_contains(x, y);
    let was_hovered = unsafe { POINTER_HOVERED };
    if hovered == was_hovered {
        return false;
    }
    unsafe { POINTER_HOVERED = hovered };
    sys::write_str(if hovered {
        "GPUI_HOVER:IN\n"
    } else {
        "GPUI_HOVER:OUT\n"
    });
    true
}

/// Handle pointer press in GPUI client area.
pub fn handle_pointer_press(_pressed: bool) {
    // Content area press handling would go here if needed
}

/// Handle pointer release in GPUI client area.
pub fn handle_pointer_release() {
    // Content area release handling would go here if needed
}

/// The launcher row at framebuffer coordinates, while the launcher is open.
pub fn launcher_entry(x: i32, y: i32) -> Option<usize> {
    if !get_launcher_open() {
        return None;
    }
    let (x, y) = to_client(x, y);
    Menu::new(client_size().width.0, &strip_layout()).row_at(x, y)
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
        let magnitude = (value as i128).unsigned_abs() as u64;
        write_u64_dec(magnitude);
    } else {
        write_u64_dec(value as u64);
    }
}
