//! G2 ring-3 GPUI proof (UAL-10): paint the packet's fixed scene through the
//! GPUI-shaped API, read the surface's physical frames back pixel-exactly,
//! present, then destroy the window. This is the proof the packet names
//! `USER_GPUI_OK`; it is shaped after upstream GPUI, not upstream-compatible.

use user_gpui::{
    Bounds, Canvas, Element, ElementId, PaintContext, Pixels, Point, Rect, Rgba, Size, Window,
    WindowError, px,
};
use userlib as sys;

use super::{die, expect};

const WIDTH: i32 = 200;
const HEIGHT: i32 = 150;
const WINDOW_X: i32 = 660;
const WINDOW_Y: i32 = 420;
const TITLE: &str = "gpui";

// Console-band refusal probe: a frame at (8, 8) intersects the top-of-screen
// console band, so gfx_window_create must refuse with EINVAL (B3's band case).
const BAND_X: i32 = 8;
const BAND_Y: i32 = 8;

const BG: Rgba = Rgba::rgb(0x1E, 0x24, 0x30);
const FG: Rgba = Rgba::rgb(0xF4, 0xF7, 0xFA);
const PANEL: Rgba = Rgba::rgb(0x40, 0xC0, 0xFF);

// The four binding read-back offsets from packet 31 §10, in bytes into the
// 200x150 32-bit surface: (y * 200 + x) * 4.
//
// The two surface probes keep their packet offsets. The two glyph probes moved
// with D-56's antialiased fontkit text (`216ad27`): the old 8x8 bitmap put ink
// at (12, 56) and (12, 58), while the DejaVu 13 px G has no coverage before
// row 58 (its first inked row starts at x=15) and is solid on its stem at
// (13, 62). The ink probe is therefore exact FG at (13, 62), and (12, 62) is
// the stem's coverage edge — a genuine partial blend, which is the
// antialiasing itself, not a tolerance.
const OFF_BG: u64 = 0;
const OFF_PANEL: u64 = 6_432;
// (12, 56): inside the run's own background box, above the ink.
const OFF_G_BOX_BG: u64 = 44_848;
// (13, 62): full-coverage ink of the G's stem.
const OFF_G_INK: u64 = 49_652;
// (12, 62): the stem's left coverage edge — 0x40 0x45 0x50, i.e. FG blended
// ~24% over the 0x1E2430 background by `fontkit::blend_over`.
const OFF_G_EDGE: u64 = 49_648;
const G_EDGE_PIXEL: u32 = 0x40_4550;

/// The packet §10 scene: background, a 184x40 accent panel at (8, 8), and the
/// text run "GPUI" at (12, 56) scale 1 (fg on bg).
struct GpuiScene;

impl Element for GpuiScene {
    fn id(&self) -> ElementId {
        ElementId::Named("gpui-scene")
    }

    fn paint(&self, cx: &mut PaintContext<'_>, bounds: Bounds<Pixels>) {
        let canvas: &mut Canvas<'_> = cx.canvas_mut();
        // Whole-client background (bounds origin is (0, 0) by Window contract).
        canvas.fill_rect(bounds, BG);
        canvas.fill_rect(
            Rect {
                origin: Point { x: px(8), y: px(8) },
                size: Size {
                    width: px(184),
                    height: px(40),
                },
            },
            PANEL,
        );
        let advance = canvas.draw_text(
            Point {
                x: px(12),
                y: px(56),
            },
            "GPUI",
            FG,
            BG,
            1,
        );
        // "GPUI" at 13 px (scale 1's em size) advances 29 px, 2026-12-08: the
        // old 8x8 bitmap's 32 is gone with the bitmap itself.
        debug_assert_eq!(advance, 29);
        let _ = advance;
    }
}

fn read_pixel(window: &Window, offset: u64) -> u32 {
    let mut buf = [0u8; 4];
    let read = window
        .read_surface(offset, &mut buf)
        .unwrap_or_else(|_| die(b"gpui surface read refused"));
    expect(read == 4, b"gpui surface read short");
    u32::from_le_bytes(buf)
}

fn expect_refused_band(err: WindowError) {
    match err {
        WindowError::Refused(errno) => expect(errno == sys::EINVAL, b"gpui band refusal errno"),
        _ => die(b"gpui band open wrong error"),
    }
}

pub fn prove() {
    // (1) Force the console-band refusal inside Window::open, then confirm the
    // real open still succeeds. Window::open unmaps+destroys the surface on a
    // window-create refusal (D-27 makes the never-mapped release safe), so the
    // 2-surface-per-process budget is intact if the cleanup worked.
    let refused = Window::open(
        px(BAND_X),
        px(BAND_Y),
        Size {
            width: px(WIDTH),
            height: px(HEIGHT),
        },
        TITLE,
    );
    match refused {
        Err(err) => expect_refused_band(err),
        Ok(mut leaked) => {
            let _ = leaked.close();
            die(b"gpui band window was created");
        }
    }

    // (2) Open the real proof window below the console band.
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
        Err(_) => die(b"gpui window open"),
    };

    // (3) Paint the fixed §10 scene through the public API.
    if window.draw(&GpuiScene).is_err() {
        let _ = window.close();
        die(b"gpui draw");
    }

    // (4) Read back the four binding pixels from the surface's physical frames
    // (kernel sample path, not the mapped VA). Per-pixel 4-byte reads; a
    // whole-surface buffer would overflow the 16 KiB ring-3 stack.
    let p0 = read_pixel(&window, OFF_BG);
    let p1 = read_pixel(&window, OFF_PANEL);
    let p2 = read_pixel(&window, OFF_G_BOX_BG);
    let p3 = read_pixel(&window, OFF_G_INK);
    let p4 = read_pixel(&window, OFF_G_EDGE);
    expect(p0 == BG.to_rgb(), b"gpui pixel bg");
    expect(p1 == PANEL.to_rgb(), b"gpui pixel panel");
    expect(p2 == BG.to_rgb(), b"gpui pixel g box bg");
    expect(p3 == FG.to_rgb(), b"gpui pixel g ink");
    expect(p4 == G_EDGE_PIXEL, b"gpui pixel g edge");

    // (5) Present (synchronous; lane timeout is the hang guard). Then destroy.
    if window.present().is_err() {
        let _ = window.close();
        die(b"gpui present");
    }
    if window.close().is_err() {
        die(b"gpui close");
    }

    sys::write_str("USER_GPUI_OK\n");
}
