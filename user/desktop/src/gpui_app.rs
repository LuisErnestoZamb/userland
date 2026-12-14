//! GPUI application: owns the entire desktop UI including chrome (tab strip,
//! status bar) and all tab content (Drivers, Chat, Editor, Terminal).
//!
//! This replaces the old presenter.rs cell-grid painter. The GPUI window is
//! the single compositor window covering the full client area. All rendering
//! goes through the GPUI widget toolkit with the ratified mmpolicy theme.

use mmpolicy::theme;
use user_gpui::{
    Bounds, Canvas, Element, ElementId, PaintContext, Pixels, Point, Rect, Rgba, Size, Window,
    WindowError, px,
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

/// Chrome dimensions.
const TAB_STRIP_HEIGHT: i32 = 36;
const STATUS_BAR_HEIGHT: i32 = 28; // Thin status strip (~28px)
const CHROME_HEIGHT: i32 = TAB_STRIP_HEIGHT + STATUS_BAR_HEIGHT;

/// Tab chip dimensions.
const TAB_CHIP_HEIGHT: i32 = 28;
const TAB_CHIP_RADIUS: i32 = 6;
const TAB_START_X: i32 = 12;
const TAB_GAP: i32 = 4;
const TAB_MIN_WIDTH: i32 = 72;
const TAB_TEXT_PADDING: i32 = 16;
const CLOSE_BTN_SIZE: i32 = 16;
const CLOSE_BTN_MARGIN: i32 = 4;

/// Launcher button dimensions.
const LAUNCHER_WIDTH: i32 = 80;
const LAUNCHER_MARGIN_RIGHT: i32 = 12;

/// Status bar content.
const STATUS_DRIVER_LABEL: &[u8] = b"Drivers: ";
const STATUS_QUIT_HINT: &[u8] = b"Quit (Esc)";

/// Theme-driven palette (no local colors).
const PANEL: Rgba = Rgba::from_rgb(theme::PANEL);
const SUNKEN: Rgba = Rgba::from_rgb(theme::SURFACE_SUNKEN);
const CHIP_ACTIVE: Rgba = Rgba::from_rgb(theme::CHIP_ACTIVE);
const CHIP_ACTIVE_HOVER: Rgba = Rgba::from_rgb(theme::CHIP_ACTIVE_HOVER);
const TEXT: Rgba = Rgba::from_rgb(theme::TEXT);
const TEXT_MUTED: Rgba = Rgba::from_rgb(theme::TEXT_MUTED);
const BORDER: Rgba = Rgba::from_rgb(theme::BORDER);
const DANGER: Rgba = Rgba::from_rgb(theme::DANGER);
const FOCUS_RING: Rgba = Rgba::from_rgb(theme::FOCUS_RING);

const TAB_COUNT: usize = 4;
const TAB_LABELS: [&str; TAB_COUNT] = ["Drivers", "Chat", "Editor", "Terminal"];

/// Active tab index (0=Drivers, 1=Chat, 2=Editor, 3=Terminal).
static mut ACTIVE_TAB: usize = 0;
static mut CLOSED_TABS: [bool; TAB_COUNT] = [false; TAB_COUNT];
static mut LAUNCHER_OPEN: bool = false;
static mut LAUNCHER_SELECTION: usize = 0;

/// Pointer state for chrome interaction.
#[derive(Clone, Copy, Default)]
struct ChromePointerState {
    hovered_tab: Option<usize>,
    pressed_tab: Option<usize>,
    hovered_close: Option<usize>,
    pressed_close: Option<usize>,
    hovered_launcher: bool,
    pressed_launcher: bool,
}

static mut CHROME_POINTER: ChromePointerState = ChromePointerState {
    hovered_tab: None,
    pressed_tab: None,
    hovered_close: None,
    pressed_close: None,
    hovered_launcher: false,
    pressed_launcher: false,
};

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

/// Chrome hit test result (tab, close button, launcher).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BarHit {
    Tab(usize),
    Close(usize),
    Launcher,
    None,
}

fn chrome_pointer() -> &'static mut ChromePointerState {
    unsafe { &mut *core::ptr::addr_of_mut!(CHROME_POINTER) }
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

/// Present the current active tab content through GPUI.
pub fn present() {
    let Some(window) = get_or_create_window() else {
        return;
    };

    let active_tab = unsafe { ACTIVE_TAB };
    let closed_tabs = unsafe { CLOSED_TABS };
    let launcher_open = unsafe { LAUNCHER_OPEN };
    let launcher_selection = unsafe { LAUNCHER_SELECTION };

    let root = DesktopRoot {
        active_tab,
        closed_tabs,
        launcher_open,
        _launcher_selection: launcher_selection,
    };

    if let Err(err) = window.draw(&root) {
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

/// Root element that paints the entire desktop: chrome + active tab content.
struct DesktopRoot {
    active_tab: usize,
    closed_tabs: [bool; TAB_COUNT],
    launcher_open: bool,
    _launcher_selection: usize,
}

impl Element for DesktopRoot {
    fn id(&self) -> ElementId {
        ElementId::Named("desktop-root")
    }

    fn paint(&self, cx: &mut PaintContext<'_>, bounds: Bounds<Pixels>) {
        let canvas = cx.canvas_mut();

        // Fill entire window with PANEL (chrome background)
        canvas.fill_rect(bounds, PANEL);

        // Paint chrome: tab strip + status bar
        let content_y = paint_chrome(
            canvas,
            bounds,
            self.active_tab,
            &self.closed_tabs,
            self.launcher_open,
            self._launcher_selection,
        );

        // Paint active tab content below chrome
        let content_bounds = Bounds {
            origin: Point {
                x: bounds.origin.x,
                y: px(content_y),
            },
            size: Size {
                width: bounds.size.width,
                height: px(bounds.size.height.0 as i32 - content_y),
            },
        };

        paint_tab_content(canvas, content_bounds, self.active_tab);
    }
}

/// Paint the chrome (tab strip + status bar) and return the content area Y origin.
fn paint_chrome(
    canvas: &mut Canvas<'_>,
    bounds: Bounds<Pixels>,
    active_tab: usize,
    closed_tabs: &[bool; TAB_COUNT],
    launcher_open: bool,
    _launcher_selection: usize,
) -> i32 {
    let width = bounds.size.width.0;
    let x0 = bounds.origin.x.0;
    let y0 = bounds.origin.y.0;

    // Tab strip background
    canvas.fill_rect(
        Rect {
            origin: Point {
                x: px(x0),
                y: px(y0),
            },
            size: Size {
                width: px(width),
                height: px(TAB_STRIP_HEIGHT),
            },
        },
        PANEL,
    );

    // Paint tab chips
    let mut x = x0 + TAB_START_X;
    let chip_y = y0 + (TAB_STRIP_HEIGHT - TAB_CHIP_HEIGHT) / 2;

    for i in 0..TAB_COUNT {
        if closed_tabs[i] {
            continue;
        }

        let label = TAB_LABELS[i];
        let is_active = i == active_tab;

        // Calculate chip width
        let label_w = (label.len() as i32 * 8) + TAB_TEXT_PADDING * 2;
        let chip_w = label_w.max(TAB_MIN_WIDTH);

        // Active tab chip color
        let chip_bg = if is_active { CHIP_ACTIVE } else { PANEL };

        // Paint rounded-top chip
        paint_rounded_top_chip(
            canvas,
            x,
            chip_y,
            chip_w,
            TAB_CHIP_HEIGHT,
            TAB_CHIP_RADIUS,
            chip_bg,
        );

        // Tab label
        let label_x = x + (chip_w - label.len() as i32 * 8) / 2;
        let label_y = chip_y + (TAB_CHIP_HEIGHT - 13) / 2 + 10; // Approximate baseline for 13px text
        let label_color = if is_active { TEXT } else { TEXT_MUTED };
        canvas.draw_text_sized(
            Point {
                x: px(label_x),
                y: px(label_y),
            },
            label,
            label_color,
            chip_bg,
            13,
        );

        // Close button (×)
        let close_x = x + chip_w - CLOSE_BTN_SIZE - CLOSE_BTN_MARGIN;
        let close_y = chip_y + (TAB_CHIP_HEIGHT - CLOSE_BTN_SIZE) / 2;
        let close_rect = Rect {
            origin: Point {
                x: px(close_x),
                y: px(close_y),
            },
            size: Size {
                width: px(CLOSE_BTN_SIZE),
                height: px(CLOSE_BTN_SIZE),
            },
        };

        let cp = chrome_pointer();
        let close_bg = if cp.pressed_close == Some(i) {
            Rgba::from_rgb(theme::press(DANGER.to_rgb()))
        } else if cp.hovered_close == Some(i) {
            Rgba::from_rgb(theme::blend(DANGER.to_rgb(), 0xFFFFFF, 35))
        } else {
            chip_bg
        };
        canvas.fill_rect(close_rect, close_bg);

        // Close × glyph
        let x_glyph_x = close_x + (CLOSE_BTN_SIZE - 8) / 2;
        let x_glyph_y = close_y + (CLOSE_BTN_SIZE - 12) / 2;
        canvas.draw_text_sized(
            Point {
                x: px(x_glyph_x),
                y: px(x_glyph_y),
            },
            "×",
            TEXT,
            close_bg,
            11,
        );

        x += chip_w + TAB_GAP;
    }

    // Launcher button
    let launcher_x = x0 + width - LAUNCHER_WIDTH - LAUNCHER_MARGIN_RIGHT;
    let launcher_rect = Rect {
        origin: Point {
            x: px(launcher_x),
            y: px(chip_y),
        },
        size: Size {
            width: px(LAUNCHER_WIDTH),
            height: px(TAB_CHIP_HEIGHT),
        },
    };

    let cp = chrome_pointer();
    let launcher_bg = if launcher_open {
        CHIP_ACTIVE
    } else if cp.pressed_launcher {
        Rgba::from_rgb(theme::press(PANEL.to_rgb()))
    } else if cp.hovered_launcher {
        Rgba::from_rgb(theme::hover(PANEL.to_rgb()))
    } else {
        PANEL
    };
    canvas.fill_rect(launcher_rect, launcher_bg);

    // Launcher label
    let launcher_label = "[launcher]";
    let launcher_label_x = launcher_x + (LAUNCHER_WIDTH - launcher_label.len() as i32 * 8) / 2;
    let launcher_label_y = chip_y + (TAB_CHIP_HEIGHT - 11) / 2 + 9;
    canvas.draw_text_sized(
        Point {
            x: px(launcher_label_x),
            y: px(launcher_label_y),
        },
        launcher_label,
        TEXT,
        launcher_bg,
        11,
    );

    // Status bar (thin strip below tab strip)
    let status_y = y0 + TAB_STRIP_HEIGHT;
    canvas.fill_rect(
        Rect {
            origin: Point {
                x: px(x0),
                y: px(status_y),
            },
            size: Size {
                width: px(width),
                height: px(STATUS_BAR_HEIGHT),
            },
        },
        SUNKEN,
    );
    // Hairline top border on status bar
    canvas.fill_rect(
        Rect {
            origin: Point {
                x: px(x0),
                y: px(status_y),
            },
            size: Size {
                width: px(width),
                height: px(1),
            },
        },
        BORDER,
    );

    // Status bar content: driver count (left) + quit hint (right)
    let driver_count = drivers::get_count();
    let mut count_buf = [b'0'; 10];
    let count_len = if driver_count == 0 {
        count_buf[0] = b'0';
        1
    } else {
        let mut v = driver_count;
        let mut tmp = [b'0'; 10];
        let mut tmp_len = 0;
        while v > 0 {
            tmp[tmp_len] = b'0' + (v % 10) as u8;
            v /= 10;
            tmp_len += 1;
        }
        for i in 0..tmp_len {
            count_buf[i] = tmp[tmp_len - 1 - i];
        }
        tmp_len
    };
    let count_str = core::str::from_utf8(&count_buf[..count_len]).unwrap_or("0");

    let status_line_h = 11; // caption text height
    let status_text_y = status_y + (STATUS_BAR_HEIGHT - status_line_h) / 2 + 9;

    // Left: "Drivers: N"
    let left_x = x0 + 12;
    canvas.draw_text_sized(
        Point {
            x: px(left_x),
            y: px(status_text_y),
        },
        core::str::from_utf8(STATUS_DRIVER_LABEL).unwrap_or(""),
        TEXT_MUTED,
        SUNKEN,
        11,
    );
    let driver_label_w = STATUS_DRIVER_LABEL.len() as i32 * 7; // Approximate
    canvas.draw_text_sized(
        Point {
            x: px(left_x + driver_label_w),
            y: px(status_text_y),
        },
        count_str,
        TEXT,
        SUNKEN,
        11,
    );

    // Right: "Quit (Esc)"
    let quit_hint = core::str::from_utf8(STATUS_QUIT_HINT).unwrap_or("");
    let quit_w = quit_hint.len() as i32 * 7;
    canvas.draw_text_sized(
        Point {
            x: px(x0 + width - 12 - quit_w),
            y: px(status_text_y),
        },
        quit_hint,
        TEXT_MUTED,
        SUNKEN,
        11,
    );

    // Return content area Y origin (below tab strip + status bar)
    y0 + CHROME_HEIGHT
}

/// Paint a rounded-top chip (tab background).
fn paint_rounded_top_chip(
    canvas: &mut Canvas<'_>,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    radius: i32,
    color: Rgba,
) {
    let r = radius.min(w / 2).min(h);
    for dy in 0..h {
        let row_y = y + dy;
        let (row_x, row_w) = if dy < r {
            let dy_f = dy as f32;
            let r_f = r as f32;
            let inset_f = r_f - sqrt_f32(r_f * r_f - (r_f - dy_f) * (r_f - dy_f));
            let inset = inset_f as i32;
            (x + inset, w - 2 * inset)
        } else {
            (x, w)
        };
        if row_w > 0 {
            canvas.fill_rect(
                Rect {
                    origin: Point {
                        x: px(row_x),
                        y: px(row_y),
                    },
                    size: Size {
                        width: px(row_w),
                        height: px(1),
                    },
                },
                color,
            );
        }
    }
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

/// Integer square root approximation for f32 (no_std compatible).
fn sqrt_f32(x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut r = x;
    for _ in 0..3 {
        r = 0.5 * (r + x / r);
    }
    r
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
/// the window frame (2px left/right, 24px top from framebuffer origin).
pub fn client_contains(x: i32, y: i32) -> bool {
    unsafe {
        if !*core::ptr::addr_of!(INITIALIZED) {
            return false;
        }
        let fb_w = *core::ptr::addr_of!(FB_WIDTH);
        let fb_h = *core::ptr::addr_of!(FB_HEIGHT);
        // Client area in framebuffer coords: x in [2, fb_w-2), y in [24, fb_h-2)
        x >= CLIENT_INSET_X
            && x < fb_w - CLIENT_INSET_X
            && y >= CLIENT_INSET_Y
            && y < fb_h - CLIENT_INSET_X
    }
}

/// Hit-test the chrome (tab strip) at framebuffer coordinates.
/// Returns which tab/close/launcher was hit, or None.
pub fn hit_test_chrome(x: i32, y: i32) -> Option<BarHit> {
    unsafe {
        if !*core::ptr::addr_of!(INITIALIZED) {
            return None;
        }
        // Convert framebuffer coords to client coords (window client area starts at (2, 24))
        let client_x = x - CLIENT_INSET_X;
        let client_y = y - CLIENT_INSET_Y;

        // Chrome is at the top of the GPUI client area (client y = 0)
        let chrome_bottom = CHROME_HEIGHT;

        if client_y < 0 || client_y >= chrome_bottom {
            return None;
        }

        let tab_strip_bottom = TAB_STRIP_HEIGHT;
        if client_y >= tab_strip_bottom {
            return None; // Status bar area - no interactive elements
        }

        // Check tabs (client-relative coordinates)
        let mut x_pos = TAB_START_X;
        let chip_y = (TAB_STRIP_HEIGHT - TAB_CHIP_HEIGHT) / 2;

        for i in 0..TAB_COUNT {
            if CLOSED_TABS[i] {
                continue;
            }

            let label = TAB_LABELS[i];
            let label_w = (label.len() as i32 * 8) + TAB_TEXT_PADDING * 2;
            let chip_w = label_w.max(TAB_MIN_WIDTH);

            if client_x >= x_pos && client_x < x_pos + chip_w {
                // Check close button
                let close_x = x_pos + chip_w - CLOSE_BTN_SIZE - CLOSE_BTN_MARGIN;
                let close_y = chip_y + (TAB_CHIP_HEIGHT - CLOSE_BTN_SIZE) / 2;
                if client_x >= close_x
                    && client_x < close_x + CLOSE_BTN_SIZE
                    && client_y >= close_y
                    && client_y < close_y + CLOSE_BTN_SIZE
                {
                    return Some(BarHit::Close(i));
                }
                return Some(BarHit::Tab(i));
            }

            x_pos += chip_w + TAB_GAP;
        }

        // Check launcher (client-relative coordinates)
        let fb_w = *core::ptr::addr_of!(FB_WIDTH);
        let launcher_x = (fb_w - 4) - LAUNCHER_WIDTH - LAUNCHER_MARGIN_RIGHT;
        let launcher_y = chip_y;
        if x >= launcher_x
            && x < launcher_x + LAUNCHER_WIDTH
            && y >= launcher_y
            && y < launcher_y + TAB_CHIP_HEIGHT
        {
            return Some(BarHit::Launcher);
        }

        None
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

/// Get launcher entry at coordinates (for launcher menu).
pub fn launcher_entry(_x: i32, _y: i32) -> Option<usize> {
    // Launcher menu is rendered in VGA cells, not GPUI
    // This would need VGA cell hit testing - for now return None
    None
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
