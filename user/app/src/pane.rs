//! One mapped surface and, while it is on the screen, its borderless window.
//!
//! The surface lives as long as the pane; only the window comes and goes, so a
//! hidden pane keeps its pixels and adds nothing to the scene.

use user_gpui::{Canvas, Size, px};
use userlib as sys;

pub struct Pane {
    surface: i64,
    pixels: *mut u32,
    pixel_count: usize,
    /// `0` while hidden.
    window: i64,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

/// The kernel's handles and addresses are positive; `0` is never a success.
fn positive(result: i64) -> Result<i64, i64> {
    match result {
        1.. => Ok(result),
        0 => Err(sys::EINVAL),
        errno => Err(errno),
    }
}

impl Pane {
    /// Create and map the surface. [`Pane::present`] opens the window.
    pub fn open(x: i32, y: i32, width: i32, height: i32) -> Result<Self, i64> {
        let (Ok(w), Ok(h)) = (u32::try_from(width), u32::try_from(height)) else {
            return Err(sys::EINVAL);
        };
        let surface = positive(sys::gfx_surface_create(w.into(), h.into()))?;
        match positive(sys::gfx_surface_map(surface)) {
            Ok(address) => Ok(Pane {
                surface,
                pixels: address as *mut u32,
                pixel_count: w as usize * h as usize,
                window: 0,
                x,
                y,
                width,
                height,
            }),
            Err(errno) => {
                let _ = sys::gfx_surface_unmap(surface);
                Err(errno)
            }
        }
    }

    /// Where the next window goes; one on the screen stays where it is.
    pub fn place(&mut self, x: i32, y: i32) {
        self.x = x;
        self.y = y;
    }

    pub fn is_shown(&self) -> bool {
        self.window != 0
    }

    pub fn paint(&mut self, paint: impl FnOnce(&mut Canvas<'_>)) {
        // SAFETY: `gfx_surface_map` returned this process's writable,
        // page-aligned mapping of exactly `width * height` u32 pixels, which
        // stays mapped until `drop` unmaps it; `&mut self` makes this
        // short-lived slice the only one.
        #[allow(unsafe_code)]
        let pixels = unsafe { core::slice::from_raw_parts_mut(self.pixels, self.pixel_count) };
        let size = Size {
            width: px(self.width),
            height: px(self.height),
        };
        paint(&mut Canvas::new(pixels, size));
    }

    /// Put the pixels on the screen. A pane that was hidden gets its window
    /// back, above every other.
    pub fn present(&mut self) -> Result<(), i64> {
        if self.window == 0 {
            // No title: no title bar and no border.
            let window = sys::gfx_window_create(self.surface, self.x, self.y, b"");
            self.window = positive(window)?;
        }
        match sys::gfx_window_present(self.window) {
            0.. => Ok(()),
            errno => {
                let _ = self.hide();
                Err(errno)
            }
        }
    }

    /// Close the window and keep the surface.
    pub fn hide(&mut self) -> Result<(), i64> {
        if self.window == 0 {
            return Ok(());
        }
        match sys::gfx_window_destroy(self.window) {
            0.. => {
                self.window = 0;
                Ok(())
            }
            errno => Err(errno),
        }
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        // A window that could not be destroyed goes with its surface: the
        // kernel removes windows without pixels before it draws.
        let _ = self.hide();
        let _ = sys::gfx_surface_unmap(self.surface);
    }
}
