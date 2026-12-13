//! Whole-panel presenter for the desktop's staged VGA cell model.
//!
//! The applications keep writing exactly the same 80x25 cell stream (the
//! desktoptest readback is therefore unchanged), but production pixels no
//! longer come from the half-height console mirror. One ring-3 surface covers
//! the client area of a full-panel compositor window; this module reads the
//! flushed cells back and presents them with `fontkit`'s antialiased glyphs.
//! Row zero is the shell's bar, rows 1..24 share every remaining pixel row.

use fontkit::{Font, GlyphCache};
use mmpolicy::theme;
use userlib as sys;

use crate::util::{ATTR_INVERSE, ATTR_TITLE};

const COLS: usize = 80;
const ROWS: usize = 25;
const BAR_HEIGHT: usize = 48;
const FRAME_CLIENT_LEFT: i32 = 2;
const FRAME_CLIENT_TOP: i32 = 24;
const FRAME_EXTRA_WIDTH: usize = 4;
const FRAME_EXTRA_HEIGHT: usize = 26;

// The chrome palette is the theme's, not a local one: the tab row is the
// chrome surface (PANEL), the active tab chip is the accent (CHIP_ACTIVE —
// blue only as the active indicator), body cells sit on the sunken content
// surface, and every glyph is the theme's primary text role. The EGA cell
// attributes keep their established *meaning* (inverse = active tab, title =
// title band, 0x07 = body); only the presented pixels are theme-driven.
const DESKTOP_TEXT: u32 = theme::TEXT;
const PANEL: u32 = theme::PANEL;
const SUNKEN: u32 = theme::SURFACE_SUNKEN;
const CHIP_ACTIVE: u32 = theme::CHIP_ACTIVE;
const CHIP_ACTIVE_HOVER: u32 = theme::CHIP_ACTIVE_HOVER;
const DANGER: u32 = theme::DANGER;

/// Pointer state for the shell-owned row. The VGA attributes keep their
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
    // SAFETY: the ring-3 desktop is single-threaded. Every public function
    // below is called sequentially from that one main loop, and no syscall
    // retains a reference to this static.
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

/// Create one tiny, never-presented probe window. The outer frame is 36x60,
/// so a successful create at `(w-36,h-60)` proves that the framebuffer reaches
/// `(w,h)`. Destroying it before returning leaves no visual fixture behind.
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
    expect(height > BAR_HEIGHT, b"framebuffer too short");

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
    let x = col * width / COLS;
    let right = (col + 1) * width / COLS;
    let (y, bottom) = if row == 0 {
        (0, BAR_HEIGHT)
    } else {
        let workspace = height - BAR_HEIGHT;
        let top = BAR_HEIGHT + (row - 1) * workspace / (ROWS - 1);
        let bottom = BAR_HEIGHT + row * workspace / (ROWS - 1);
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
}

fn colors(attr: u8) -> (u32, u32) {
    match attr {
        ATTR_INVERSE => (CHIP_ACTIVE, DESKTOP_TEXT),
        ATTR_TITLE => (PANEL, DESKTOP_TEXT),
        _ => (SUNKEN, DESKTOP_TEXT),
    }
}

fn tab_at_column(col: usize) -> Option<usize> {
    match col {
        0..=8 => Some(0),
        9..=19 => Some(1),
        20..=32 => Some(2),
        _ => None,
    }
}

fn chrome_background(col: usize, attr: u8, state: ChromeState) -> Option<u32> {
    if (54..=63).contains(&col) {
        let base = if state.launcher_open {
            CHIP_ACTIVE
        } else {
            PANEL
        };
        return if state.pressed_launcher {
            Some(theme::press(base))
        } else if state.hovered_launcher {
            Some(theme::hover(base))
        } else if state.launcher_open {
            Some(CHIP_ACTIVE_HOVER)
        } else {
            None
        };
    }
    let tab = tab_at_column(col)?;
    let (base, _) = colors(attr);
    let close = matches!(col, 8 | 19 | 32);
    if close && state.pressed_close == Some(tab) {
        Some(theme::press(base))
    } else if close && state.hovered_close == Some(tab) {
        // The destructive affordance leans red, not white — that mix keeps its
        // target but runs through the theme's blender.
        Some(theme::blend(base, DANGER, 35))
    } else if state.pressed_tab == Some(tab) {
        Some(theme::press(base))
    } else if state.hovered_tab == Some(tab) {
        Some(theme::hover(base))
    } else {
        None
    }
}

fn draw_cell(
    canvas: &mut Canvas<'_>,
    cache: &mut GlyphCache,
    font: &Font<'_>,
    rect: Rect,
    row: usize,
    glyph: u8,
    attr: u8,
    background_override: Option<u32>,
) {
    let (background, foreground) = colors(attr);
    canvas.fill(rect, background_override.unwrap_or(background));
    if glyph == b' ' || rect.w == 0 || rect.h == 0 {
        return;
    }
    let character = if glyph.is_ascii() && !glyph.is_ascii_control() {
        char::from(glyph)
    } else {
        '?'
    };
    let px = if row == 0 {
        15
    } else {
        rect.w.min(18).min(rect.h.saturating_sub(6)).clamp(8, 32) as u8
    };
    let bitmap = match cache.get(font, character, px) {
        Ok(bitmap) => bitmap,
        Err(_) => fatal(b"glyph rasterization"),
    };
    let advance = (bitmap.advance_q6 + 32) / 64;
    let pen_x = rect.x as i32 + (rect.w as i32 - advance) / 2;
    let line = font.ascent_px(px) + font.descent_px(px);
    let baseline = rect.y as i32 + (rect.h as i32 - line) / 2 + font.ascent_px(px);
    for gy in 0..bitmap.height as usize {
        for gx in 0..bitmap.width as usize {
            let coverage = bitmap.coverage_at(gx, gy);
            let x = pen_x + i32::from(bitmap.left) + gx as i32;
            let y = baseline - i32::from(bitmap.top) + gy as i32;
            canvas.blend(x, y, rect, coverage, foreground);
        }
    }
}

/// Present the already-flushed cell stream. A peek reads the kernel's RAM text
/// buffer in whole-panel mode, not the disabled pixel mirror, so this is the
/// same byte source as every established desktoptest cell assertion.
fn present_rows(state: ChromeState, chrome_only: bool) {
    let (mapping, width, height, window) = {
        let this = presenter();
        (this.mapping, this.width, this.height, this.window)
    };
    expect(
        mapping > 0 && width > 0 && height > BAR_HEIGHT,
        b"not initialized",
    );
    let font = match fontkit::embedded_font() {
        Ok(font) => font,
        Err(_) => fatal(b"embedded font"),
    };
    // SAFETY: `mapping` is the live page-aligned mapping returned for exactly
    // `width * height` u32 pixels. It remains owned by this process and mapped
    // for the desktop's lifetime; the kernel surface registry owns the frames.
    let pixels = unsafe {
        core::slice::from_raw_parts_mut(mapping as *mut u32, width.saturating_mul(height))
    };
    let mut canvas = Canvas {
        pixels,
        width,
        height,
    };
    let rows = if chrome_only { 1 } else { ROWS };
    for row in 0..rows {
        for col in 0..COLS {
            let (glyph, attr) = sys::vga_peek(col as u16, row as u16).unwrap_or((b'?', 0x07));
            let rect = cell_rect(width, height, col, row);
            let background = if row == 0 {
                chrome_background(col, attr, state)
            } else {
                None
            };
            draw_cell(
                &mut canvas,
                &mut presenter().cache.cache,
                &font,
                rect,
                row,
                glyph,
                attr,
                background,
            );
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

/// Hover/press transitions redraw only the bar's source cells. The compositor
/// still validates the scene, but every pixel outside the bar remains identical
/// (and no application cell is re-rasterized on a pointer-motion record).
pub fn present_chrome() {
    let state = presenter().state;
    present_rows(state, true);
}

/// Screen offset of the surface's client origin. Kept public for the pointer
/// hit-test, which consumes framebuffer-relative mouse coordinates.
pub const fn client_origin() -> (i32, i32) {
    (FRAME_CLIENT_LEFT, FRAME_CLIENT_TOP)
}

pub const fn bar_height() -> i32 {
    BAR_HEIGHT as i32
}

/// `(surface width, surface height, framebuffer width, framebuffer height)`.
pub fn geometry() -> (i32, i32, i32, i32) {
    let this = presenter();
    (
        this.width as i32,
        this.height as i32,
        (this.width + FRAME_EXTRA_WIDTH) as i32,
        (this.height + FRAME_EXTRA_HEIGHT) as i32,
    )
}

/// Inverse of the presenter's cell layout, with outer edges included and the
/// right/bottom surface edge excluded. No pointer coordinate can index a cell
/// outside the 80x25 model.
pub fn cell_at(x: i32, y: i32) -> Option<(usize, usize)> {
    let this = presenter();
    if x < 0 || y < 0 || x >= this.width as i32 || y >= this.height as i32 {
        return None;
    }
    let col = (x as usize).saturating_mul(COLS) / this.width;
    let row = if (y as usize) < BAR_HEIGHT {
        0
    } else {
        1 + (y as usize - BAR_HEIGHT).saturating_mul(ROWS - 1) / (this.height - BAR_HEIGHT)
    };
    Some((col.min(COLS - 1), row.min(ROWS - 1)))
}
