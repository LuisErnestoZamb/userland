//! Whole-panel presenter for the desktop's staged VGA cell model.
//!
//! The applications keep writing exactly the same 80x25 cell stream (the
//! desktoptest readback is therefore unchanged), but production pixels no
//! longer come from the half-height console mirror. One ring-3 surface covers
//! the client area of a full-panel compositor window; this module reads the
//! flushed cells back and presents them with `fontkit`'s antialiased glyphs.
//!
//! Browser-style chrome (per operator redesign):
//! - Full-height dark theme (PANEL ~#1e1e1e)
//! - Tab strip at top: rounded active tab (CHIP_ACTIVE blue), inactive muted
//! - Thin status bar below tab strip: build string / driver count
//! - Content area fills remaining space, rendered from VGA cells on SUNKEN surface

use fontkit::{Font, GlyphCache};
use mmpolicy::theme;
use userlib as sys;

use crate::util::{ATTR_INVERSE, ATTR_TEXT, ATTR_TITLE};

/// Integer square root approximation for f32 (no_std compatible).
/// Returns floor(sqrt(x)) for x >= 0.
fn sqrt_f32(x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    // Newton's method: 3 iterations for good precision
    let mut r = x;
    for _ in 0..3 {
        r = 0.5 * (r + x / r);
    }
    r
}

const COLS: usize = 80;
const ROWS: usize = 25;
const TAB_STRIP_HEIGHT: usize = 36;
const CHROME_HEIGHT: usize = TAB_STRIP_HEIGHT;
const FRAME_CLIENT_LEFT: i32 = 2;
const FRAME_CLIENT_TOP: i32 = 24;
const FRAME_EXTRA_WIDTH: usize = 4;
const FRAME_EXTRA_HEIGHT: usize = 26;

// Theme-driven palette (no local colors)
const PANEL: u32 = theme::PANEL;
const SUNKEN: u32 = theme::SURFACE_SUNKEN;
const CHIP_ACTIVE: u32 = theme::CHIP_ACTIVE;
const CHIP_ACTIVE_HOVER: u32 = theme::CHIP_ACTIVE_HOVER;
const TEXT: u32 = theme::TEXT;
const TEXT_MUTED: u32 = theme::TEXT_MUTED;
const BORDER: u32 = theme::BORDER;
const DANGER: u32 = theme::DANGER;

/// Pointer state for the shell-owned chrome. VGA attributes keep their
/// established meaning; these states affect only the presented pixels.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct ChromeState {
    pub hovered_tab: Option<usize>,
    pub pressed_tab: Option<usize>,
    pub hovered_close: Option<usize>,
    pub pressed_close: Option<usize>,
    pub hovered_launcher: bool,
    pub pressed_launcher: bool,
    pub launcher_open: bool,
    pub driver_count: u64,
}

/// `GlyphCache::new()` is deliberately all-zero. The desktop ELF gate refuses
/// NOBITS/.bss, so its storage lives beside a nonzero, runtime-checked byte in
/// the one presenter static. That keeps the whole allocation file-backed.
struct CacheStorage {
    elf_data_sentinel: u8,
    cache: GlyphCache,
}

struct Presenter {
    surface: i64,
    window: i64,
    mapping: i64,
    width: usize,
    height: usize,
    state: ChromeState,
    cache: CacheStorage,
}

impl Presenter {
    const fn new() -> Self {
        Self {
            surface: 0,
            window: 0,
            mapping: 0,
            width: 1,
            height: 1,
            state: ChromeState {
                hovered_tab: None,
                pressed_tab: None,
                hovered_close: None,
                pressed_close: None,
                hovered_launcher: false,
                pressed_launcher: false,
                launcher_open: false,
                driver_count: 0,
            },
            cache: CacheStorage {
                elf_data_sentinel: 0xA5,
                cache: GlyphCache::new(),
            },
        }
    }
}

static mut PRESENTER: Presenter = Presenter::new();

fn presenter() -> &'static mut Presenter {
    unsafe { &mut *core::ptr::addr_of_mut!(PRESENTER) }
}

fn fatal(what: &[u8]) -> ! {
    sys::write_str("FATAL: desktop presenter: ");
    let _ = sys::write(2, what);
    sys::write_str("\n");
    sys::exit(1)
}

fn expect(ok: bool, what: &[u8]) {
    if !ok {
        fatal(what);
    }
}

fn probe_reaches(surface: i64, x: i32, y: i32) -> bool {
    let window = sys::gfx_window_create(surface, x, y, b"p");
    if window <= 0 {
        return false;
    }
    expect(
        sys::gfx_window_destroy(window) == 0,
        b"probe window destroy",
    );
    true
}

fn framebuffer_geometry() -> (usize, usize) {
    let surface = sys::gfx_surface_create(32, 34);
    expect(surface > 0, b"geometry probe surface");
    let mapping = sys::gfx_surface_map(surface);
    expect(mapping > 0, b"geometry probe map");

    let width = if probe_reaches(surface, 1280 - 36, 0) {
        1280
    } else if probe_reaches(surface, 1024 - 36, 0) {
        1024
    } else {
        864
    };
    let height = if probe_reaches(surface, 0, 800 - 60) {
        800
    } else if probe_reaches(surface, 0, 768 - 60) {
        768
    } else {
        600
    };
    expect(
        sys::gfx_surface_unmap(surface) == 0,
        b"geometry probe unmap",
    );
    (width, height)
}

pub fn init() {
    let (framebuffer_width, framebuffer_height) = framebuffer_geometry();
    let width = framebuffer_width - FRAME_EXTRA_WIDTH;
    let height = framebuffer_height - FRAME_EXTRA_HEIGHT;
    expect(height > CHROME_HEIGHT, b"framebuffer too short");

    let surface = sys::gfx_surface_create(width as u64, height as u64);
    expect(surface > 0, b"workspace surface create");
    let mapping = sys::gfx_surface_map(surface);
    expect(
        mapping > 0 && (mapping as u64).is_multiple_of(4096),
        b"workspace surface map",
    );
    let window = sys::gfx_window_create(surface, 0, 0, b"reemplazo");
    expect(window > 0, b"workspace window create");

    let this = presenter();
    expect(this.cache.elf_data_sentinel == 0xA5, b"cache storage");
    this.surface = surface;
    this.window = window;
    this.mapping = mapping;
    this.width = width;
    this.height = height;
}

#[derive(Clone, Copy)]
struct Rect {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

fn cell_rect(width: usize, height: usize, col: usize, row: usize) -> Rect {
    let content_top = CHROME_HEIGHT;
    let content_height = height.saturating_sub(content_top);
    let x = col * width / COLS;
    let right = (col + 1) * width / COLS;
    let (y, bottom) = if row == 0 {
        (0, CHROME_HEIGHT)
    } else {
        let top = content_top + (row - 1) * content_height / (ROWS - 1);
        let bottom = content_top + row * content_height / (ROWS - 1);
        (top, bottom)
    };
    Rect {
        x,
        y,
        w: right - x,
        h: bottom - y,
    }
}

struct Canvas<'a> {
    pixels: &'a mut [u32],
    width: usize,
    height: usize,
}

impl Canvas<'_> {
    fn fill(&mut self, rect: Rect, color: u32) {
        let right = rect.x.saturating_add(rect.w).min(self.width);
        let bottom = rect.y.saturating_add(rect.h).min(self.height);
        for y in rect.y.min(self.height)..bottom {
            for x in rect.x.min(self.width)..right {
                if let Some(index) = y.checked_mul(self.width).and_then(|n| n.checked_add(x))
                    && let Some(pixel) = self.pixels.get_mut(index)
                {
                    *pixel = color;
                }
            }
        }
    }

    fn fill_fast(&mut self, x: usize, y: usize, w: usize, h: usize, color: u32) {
        let right = (x + w).min(self.width);
        let bottom = (y + h).min(self.height);
        for row in y..bottom {
            let base = row * self.width + x;
            let end = base + (right - x);
            if end <= self.pixels.len() {
                for px in &mut self.pixels[base..end] {
                    *px = color;
                }
            }
        }
    }

    fn blend(&mut self, x: i32, y: i32, clip: Rect, coverage: u8, foreground: u32) {
        if coverage == 0 || x < 0 || y < 0 {
            return;
        }
        let (x, y) = (x as usize, y as usize);
        if x < clip.x
            || y < clip.y
            || x >= clip.x.saturating_add(clip.w)
            || y >= clip.y.saturating_add(clip.h)
            || x >= self.width
            || y >= self.height
        {
            return;
        }
        let Some(index) = y.checked_mul(self.width).and_then(|n| n.checked_add(x)) else {
            return;
        };
        let Some(pixel) = self.pixels.get_mut(index) else {
            return;
        };
        *pixel = fontkit::blend_over(coverage, foreground, *pixel);
    }

    fn fill_rounded_top(
        &mut self,
        x: usize,
        y: usize,
        w: usize,
        h: usize,
        radius: usize,
        color: u32,
    ) {
        let r = radius.min(w / 2).min(h);
        for dy in 0..h {
            let row_y = y + dy;
            if row_y >= self.height {
                break;
            }
            let (row_x, row_w) = if dy < r {
                let dy_f = dy as f32;
                let r_f = r as f32;
                let inset_f = r_f - sqrt_f32(r_f * r_f - (r_f - dy_f) * (r_f - dy_f));
                let inset = inset_f as usize;
                (x + inset, w.saturating_sub(2 * inset))
            } else {
                (x, w)
            };
            if row_w > 0 {
                self.fill_fast(row_x, row_y, row_w, 1, color);
            }
        }
    }
}

const TAB_COUNT: usize = 4;
const TAB_START_X: usize = 12;
const TAB_GAP: usize = 4;
const TAB_MIN_WIDTH: usize = 72;
const TAB_TEXT_PADDING: usize = 16;
const CLOSE_BTN_SIZE: usize = 16;
const CLOSE_BTN_MARGIN: usize = 4;

const TAB_LABELS: [&[u8]; TAB_COUNT] = [b"Drivers", b"Chat", b"Editor", b"Terminal"];

fn tab_rects(_width: usize) -> [Rect; TAB_COUNT] {
    let mut rects = [Rect {
        x: 0,
        y: 0,
        w: 0,
        h: 0,
    }; TAB_COUNT];
    let mut x = TAB_START_X;
    for i in 0..TAB_COUNT {
        let label_len = TAB_LABELS[i].len();
        let tab_w = (label_len * 8 + TAB_TEXT_PADDING * 2).max(TAB_MIN_WIDTH);
        rects[i] = Rect {
            x,
            y: 0,
            w: tab_w,
            h: TAB_STRIP_HEIGHT,
        };
        x += tab_w + TAB_GAP;
    }
    rects
}

fn close_btn_rect(tab_rect: Rect) -> Rect {
    Rect {
        x: tab_rect.x + tab_rect.w - CLOSE_BTN_SIZE - CLOSE_BTN_MARGIN,
        y: (TAB_STRIP_HEIGHT - CLOSE_BTN_SIZE) / 2,
        w: CLOSE_BTN_SIZE,
        h: CLOSE_BTN_SIZE,
    }
}

fn launcher_rect(width: usize) -> Rect {
    let launcher_w = 80;
    Rect {
        x: width.saturating_sub(launcher_w + 12),
        y: 0,
        w: launcher_w,
        h: TAB_STRIP_HEIGHT,
    }
}

fn draw_text(
    canvas: &mut Canvas<'_>,
    font: &Font<'_>,
    text: &[u8],
    x: i32,
    y: i32,
    clip: Rect,
    px: u8,
    fg: u32,
) {
    let mut char_x = x;
    for &byte in text {
        let ch = if byte.is_ascii() && !byte.is_ascii_control() {
            char::from(byte)
        } else {
            '?'
        };
        let bitmap = match presenter().cache.cache.get(&font, ch, px) {
            Ok(b) => b,
            Err(_) => continue,
        };
        let advance = (bitmap.advance_q6 + 32) / 64;
        let line = font.ascent_px(px) + font.descent_px(px);
        let baseline = y + (clip.h as i32 - line) / 2 + font.ascent_px(px);
        for gy in 0..bitmap.height as usize {
            for gx in 0..bitmap.width as usize {
                let coverage = bitmap.coverage_at(gx, gy);
                let px_x = char_x + i32::from(bitmap.left) + gx as i32;
                let px_y = baseline - i32::from(bitmap.top) + gy as i32;
                canvas.blend(px_x, px_y, clip, coverage, fg);
            }
        }
        char_x += advance as i32;
    }
}

fn present_rows(state: ChromeState, chrome_only: bool) {
    let (mapping, width, height, window) = {
        let this = presenter();
        (this.mapping, this.width, this.height, this.window)
    };
    expect(
        mapping > 0 && width > 0 && height > CHROME_HEIGHT,
        b"not initialized",
    );
    let font = match fontkit::embedded_font() {
        Ok(font) => font,
        Err(_) => fatal(b"embedded font"),
    };
    let pixels = unsafe {
        core::slice::from_raw_parts_mut(mapping as *mut u32, width.saturating_mul(height))
    };
    let mut canvas = Canvas {
        pixels,
        width,
        height,
    };

    // 1. Fill entire surface with PANEL (chrome background)
    canvas.fill_fast(0, 0, width, height, PANEL);

    // 2. Draw tab strip background
    canvas.fill_fast(0, 0, width, TAB_STRIP_HEIGHT, PANEL);

    // 3. Draw tabs
    let tab_rects = tab_rects(width);
    for i in 0..TAB_COUNT {
        let rect = tab_rects[i];
        let col = match i {
            0 => 0,
            1 => 9,
            2 => 20,
            3 => 33,
            _ => 0,
        };
        let attr = sys::vga_peek(col as u16, 0)
            .map(|(_, a)| a)
            .unwrap_or(ATTR_TITLE);
        let is_active_attr = attr == ATTR_INVERSE;

        let base_bg = if is_active_attr { CHIP_ACTIVE } else { PANEL };
        let _base_fg = if is_active_attr { TEXT } else { TEXT_MUTED };

        let bg = if state.pressed_tab == Some(i) {
            theme::press(base_bg)
        } else if state.hovered_tab == Some(i) {
            theme::hover(base_bg)
        } else {
            base_bg
        };
        let fg = if is_active_attr { TEXT } else { TEXT_MUTED };

        canvas.fill_rounded_top(rect.x, rect.y, rect.w, rect.h, 8, bg);

        // Draw tab label centered
        let label = TAB_LABELS[i];
        let px = 13;
        let bitmap = match presenter().cache.cache.get(&font, label[0] as char, px) {
            Ok(b) => b,
            Err(_) => continue,
        };
        let advance = (bitmap.advance_q6 + 32) / 64;
        let text_width = (label.len() as i32 * advance) as usize;
        let pen_x = rect.x as i32 + (rect.w as i32 - text_width as i32) / 2;
        let line = font.ascent_px(px) + font.descent_px(px);
        let baseline = rect.y as i32 + (rect.h as i32 - line) / 2 + font.ascent_px(px);

        draw_text(
            &mut canvas,
            &font,
            label,
            pen_x,
            baseline - font.ascent_px(px),
            rect,
            px,
            fg,
        );

        // Close button
        let close_rect = close_btn_rect(rect);
        let close_bg = if state.pressed_close == Some(i) {
            theme::press(bg)
        } else if state.hovered_close == Some(i) {
            theme::blend(bg, DANGER, 35)
        } else {
            bg
        };
        canvas.fill_fast(
            close_rect.x,
            close_rect.y,
            close_rect.w,
            close_rect.h,
            close_bg,
        );
        draw_text(
            &mut canvas,
            &font,
            b"x",
            close_rect.x as i32 + (close_rect.w as i32 - 8) / 2,
            close_rect.y as i32 + (close_rect.h as i32 - 14) / 2,
            close_rect,
            11,
            TEXT,
        );
    }

    // 4. Launcher
    let launcher_rect = launcher_rect(width);
    let launcher_bg = if state.launcher_open {
        CHIP_ACTIVE
    } else {
        PANEL
    };
    let launcher_bg = if state.pressed_launcher {
        theme::press(launcher_bg)
    } else if state.hovered_launcher {
        theme::hover(launcher_bg)
    } else if state.launcher_open {
        CHIP_ACTIVE_HOVER
    } else {
        launcher_bg
    };
    canvas.fill_fast(
        launcher_rect.x,
        launcher_rect.y,
        launcher_rect.w,
        launcher_rect.h,
        launcher_bg,
    );
    draw_text(
        &mut canvas,
        &font,
        b"[launcher]",
        launcher_rect.x as i32 + 8,
        launcher_rect.y as i32 + (launcher_rect.h as i32 - 14) / 2,
        launcher_rect,
        11,
        TEXT,
    );

    // 5. Content area (directly below tab strip, no status bar)
    if !chrome_only {
        let content_top = CHROME_HEIGHT;
        let content_height = height.saturating_sub(content_top);
        canvas.fill_fast(0, content_top, width, content_height, SUNKEN);

        for row in 1..ROWS {
            for col in 0..COLS {
                let (glyph, attr) =
                    sys::vga_peek(col as u16, row as u16).unwrap_or((b' ', ATTR_TEXT));
                let rect = cell_rect(width, height, col, row);
                if glyph == b' ' || rect.w == 0 || rect.h == 0 {
                    continue;
                }
                let ch = if glyph.is_ascii() && !glyph.is_ascii_control() {
                    char::from(glyph)
                } else {
                    '?'
                };
                let fg = match attr {
                    ATTR_INVERSE => TEXT,
                    ATTR_TITLE => TEXT_MUTED,
                    _ => TEXT,
                };
                let px = rect.w.min(18).min(rect.h.saturating_sub(6)).clamp(8, 32) as u8;
                let bitmap = match presenter().cache.cache.get(&font, ch, px) {
                    Ok(b) => b,
                    Err(_) => continue,
                };
                let advance = (bitmap.advance_q6 + 32) / 64;
                let pen_x = rect.x as i32 + (rect.w as i32 - advance as i32) / 2;
                let line = font.ascent_px(px) + font.descent_px(px);
                let baseline = rect.y as i32 + (rect.h as i32 - line) / 2 + font.ascent_px(px);
                // Convert char to single-byte string for draw_text
                let mut ch_buf = [0u8; 4];
                let ch_len = ch.encode_utf8(&mut ch_buf).len();
                draw_text(
                    &mut canvas,
                    &font,
                    &ch_buf[..ch_len],
                    pen_x,
                    baseline - font.ascent_px(px),
                    rect,
                    px,
                    fg,
                );
            }
        }
    }

    expect(sys::gfx_window_present(window) == 0, b"workspace present");
}

pub fn set_chrome_state(state: ChromeState) {
    presenter().state = state;
}

pub fn present() {
    let state = presenter().state;
    present_rows(state, false);
}

pub fn present_chrome() {
    let state = presenter().state;
    present_rows(state, true);
}

pub const fn client_origin() -> (i32, i32) {
    (FRAME_CLIENT_LEFT, FRAME_CLIENT_TOP)
}

pub const fn chrome_height() -> i32 {
    CHROME_HEIGHT as i32
}

pub fn geometry() -> (i32, i32, i32, i32) {
    let this = presenter();
    (
        this.width as i32,
        this.height as i32,
        (this.width + FRAME_EXTRA_WIDTH) as i32,
        (this.height + FRAME_EXTRA_HEIGHT) as i32,
    )
}

pub fn cell_at(x: i32, y: i32) -> Option<(usize, usize)> {
    let this = presenter();
    if x < 0 || y < 0 || x >= this.width as i32 || y >= this.height as i32 {
        return None;
    }
    let col = (x as usize).saturating_mul(COLS) / this.width;
    let content_top = CHROME_HEIGHT;
    let row = if (y as usize) < content_top {
        0
    } else {
        1 + (y as usize - content_top).saturating_mul(ROWS - 1) / (this.height - content_top)
    };
    Some((col.min(COLS - 1), row.min(ROWS - 1)))
}

/// Hit-test a tab at the given framebuffer coordinates.
/// Returns the tab index if a tab was hit, or None.
pub fn hit_test_tab(x: i32, y: i32) -> Option<usize> {
    let this = presenter();
    if x < 0 || y < 0 || x >= this.width as i32 || y >= this.height as i32 {
        return None;
    }
    if y >= TAB_STRIP_HEIGHT as i32 {
        return None;
    }
    let tab_rects = tab_rects(this.width);
    for (i, rect) in tab_rects.iter().enumerate() {
        if x >= rect.x as i32 && x < (rect.x + rect.w) as i32 {
            return Some(i);
        }
    }
    None
}

/// Hit-test a close button at the given framebuffer coordinates.
/// Returns the tab index if a close button was hit, or None.
pub fn hit_test_close(x: i32, y: i32) -> Option<usize> {
    let this = presenter();
    if x < 0 || y < 0 || x >= this.width as i32 || y >= this.height as i32 {
        return None;
    }
    if y >= TAB_STRIP_HEIGHT as i32 {
        return None;
    }
    let tab_rects = tab_rects(this.width);
    for (i, rect) in tab_rects.iter().enumerate() {
        let close_rect = close_btn_rect(*rect);
        if x >= close_rect.x as i32
            && x < (close_rect.x + close_rect.w) as i32
            && y >= close_rect.y as i32
            && y < (close_rect.y + close_rect.h) as i32
        {
            return Some(i);
        }
    }
    None
}

/// Hit-test the launcher at the given framebuffer coordinates.
pub fn hit_test_launcher(x: i32, y: i32) -> bool {
    let this = presenter();
    if x < 0 || y < 0 || x >= this.width as i32 || y >= this.height as i32 {
        return false;
    }
    if y >= TAB_STRIP_HEIGHT as i32 {
        return false;
    }
    let launcher_rect = launcher_rect(this.width);
    x >= launcher_rect.x as i32 && x < (launcher_rect.x + launcher_rect.w) as i32
}

/// Render the drivers table directly into the presenter's content area (no GPUI).
/// This replaces the floating GPUI window for the Drivers tab.
pub fn present_drivers_content() {
    let (mapping, width, height, window) = {
        let this = presenter();
        (this.mapping, this.width, this.height, this.window)
    };
    expect(
        mapping > 0 && width > 0 && height > CHROME_HEIGHT,
        b"not initialized",
    );
    let font = match fontkit::embedded_font() {
        Ok(font) => font,
        Err(_) => fatal(b"embedded font"),
    };
    let pixels = unsafe {
        core::slice::from_raw_parts_mut(mapping as *mut u32, width.saturating_mul(height))
    };
    let mut canvas = Canvas {
        pixels,
        width,
        height,
    };

    let content_top = CHROME_HEIGHT;
    let content_height = height.saturating_sub(content_top);
    canvas.fill_fast(0, content_top, width, content_height, SUNKEN);

    // Load driver data
    crate::drivers::load_for_paint();
    let count = crate::drivers::get_count_for_paint();
    let entries = crate::drivers::get_entries_for_paint();

    // Header row
    let header = "PCI location  Vendor:Device  Class        Name                          State";
    let header_y = content_top + 4;
    let header_clip = Rect {
        x: 8,
        y: header_y,
        w: width.saturating_sub(16),
        h: 20,
    };
    draw_text(
        &mut canvas,
        &font,
        header.as_bytes(),
        8,
        (header_y + 14) as i32,
        header_clip,
        12,
        TEXT_MUTED,
    );

    // List rows
    let row_h = 18;
    let max_rows = content_height.saturating_sub(30) / row_h;
    let total = count as usize;
    let scroll = crate::drivers::get_scroll_for_paint();
    let scroll = scroll.min(total.saturating_sub(max_rows));
    let first = total
        .saturating_sub(max_rows)
        .saturating_sub(scroll)
        .min(total.saturating_sub(1));

    for visible in 0..max_rows {
        let idx = first + visible;
        if idx >= total {
            break;
        }
        let entry = &entries[idx];
        let y = header_y + 20 + (visible * row_h);

        // PCI location: BB:DD.F
        let mut loc = [b' '; 16];
        let mut pos = 0;
        fn hex_byte(buf: &mut [u8], pos: &mut usize, v: u8) {
            let hi = (v >> 4) & 0xF;
            let lo = v & 0xF;
            buf[*pos] = if hi < 10 { b'0' + hi } else { b'A' + hi - 10 };
            *pos += 1;
            buf[*pos] = if lo < 10 { b'0' + lo } else { b'A' + lo - 10 };
            *pos += 1;
        }
        hex_byte(&mut loc, &mut pos, entry.bus);
        loc[pos] = b':';
        pos += 1;
        hex_byte(&mut loc, &mut pos, entry.device);
        loc[pos] = b'.';
        pos += 1;
        hex_byte(&mut loc, &mut pos, entry.function);
        let loc_str = core::str::from_utf8(&loc[..pos]).unwrap_or("?");

        // Vendor:Device
        let mut vd = [b' '; 16];
        pos = 0;
        hex_byte(&mut vd, &mut pos, (entry.vendor_id >> 8) as u8);
        hex_byte(&mut vd, &mut pos, entry.vendor_id as u8);
        vd[pos] = b':';
        pos += 1;
        hex_byte(&mut vd, &mut pos, (entry.device_id >> 8) as u8);
        hex_byte(&mut vd, &mut pos, entry.device_id as u8);
        let vd_str = core::str::from_utf8(&vd[..pos]).unwrap_or("?");

        // Class
        let class_str =
            crate::drivers::class_str_for_paint(entry.class, entry.subclass, entry.prog_if);
        let class_str = core::str::from_utf8(class_str).unwrap_or("?");

        // Name
        let name_len = entry.name.iter().position(|&b| b == 0).unwrap_or(64);
        let name = core::str::from_utf8(&entry.name[..name_len]).unwrap_or("?");

        // State
        let state_str = crate::drivers::state_str_for_paint(entry.state);
        let state_str = core::str::from_utf8(state_str).unwrap_or("?");

        // Build line
        let mut line_buf = [b' '; 120];
        let mut line_len = 0usize;
        let _ = crate::util::copy_bytes(&mut line_buf[line_len..], loc_str.as_bytes());
        line_len += loc_str.len();
        let _ = crate::util::copy_bytes(&mut line_buf[line_len..], b"  ");
        line_len += 2;
        let _ = crate::util::copy_bytes(&mut line_buf[line_len..], vd_str.as_bytes());
        line_len += vd_str.len();
        let _ = crate::util::copy_bytes(&mut line_buf[line_len..], b"  ");
        line_len += 2;
        let _ = crate::util::copy_bytes(&mut line_buf[line_len..], class_str.as_bytes());
        line_len += class_str.len();
        let _ = crate::util::copy_bytes(&mut line_buf[line_len..], b"  ");
        line_len += 2;
        // Pad name to 30 chars
        let name_bytes = name.as_bytes();
        let name_display_len = name_bytes.len().min(30);
        let _ = crate::util::copy_bytes(&mut line_buf[line_len..], &name_bytes[..name_display_len]);
        line_len += name_display_len;
        for _ in name_display_len..30 {
            if line_len < line_buf.len() {
                line_buf[line_len] = b' ';
                line_len += 1;
            }
        }
        let _ = crate::util::copy_bytes(&mut line_buf[line_len..], b"  ");
        line_len += 2;
        let _ = crate::util::copy_bytes(&mut line_buf[line_len..], state_str.as_bytes());
        line_len += state_str.len();
        let line = core::str::from_utf8(&line_buf[..line_len]).unwrap_or("?");

        let fg = if entry.state == 2 { TEXT } else { TEXT_MUTED };
        let row_clip = Rect {
            x: 8,
            y,
            w: width.saturating_sub(16),
            h: row_h,
        };
        draw_text(
            &mut canvas,
            &font,
            line.as_bytes(),
            8,
            (y + 14) as i32,
            row_clip,
            12,
            fg,
        );
    }

    // Scrollbar indicator (simple)
    if total > max_rows {
        let bar_x = width - 10;
        let bar_y = content_top + 30;
        let bar_h = content_height - 30;
        let thumb_h = ((max_rows as f32 / total as f32) * bar_h as f32) as usize;
        let thumb_y = bar_y
            + ((scroll as f32 / total.saturating_sub(max_rows) as f32) * (bar_h - thumb_h) as f32)
                as usize;
        canvas.fill_fast(bar_x, bar_y, 6, bar_h, BORDER);
        canvas.fill_fast(bar_x, thumb_y, 6, thumb_h.max(10), CHIP_ACTIVE);
    }

    expect(sys::gfx_window_present(window) == 0, b"workspace present");
}
