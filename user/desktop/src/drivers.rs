//! Drivers tab: read-only list of detected PCI devices and driver state.
//!
//! Reads the kernel's driver table via the `driver_info` syscall (ABI 78).
//! Renders one row per device with location, vendor/device IDs, class, name, and state.

use userlib as sys;

use crate::util::{ATTR_INVERSE, ATTR_TEXT, ATTR_TITLE, Screen, append, append_u64, copy_bytes};

const MAX_ENTRIES: usize = 64;
const ENTRY_SIZE: usize = sys::DRIVER_INFO_ENTRY_SIZE;

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct DriverEntry {
    pub bus: u8,
    pub device: u8,
    pub function: u8,
    pub _reserved0: u8,
    pub vendor_id: u16,
    pub device_id: u16,
    pub class: u8,
    pub subclass: u8,
    pub prog_if: u8,
    pub revision: u8,
    pub state: u8,
    pub name: [u8; 64],
    pub _reserved1: [u8; 3],
}

const _: () = assert!(core::mem::size_of::<DriverEntry>() == ENTRY_SIZE);

struct DriversTab {
    entries: [DriverEntry; MAX_ENTRIES],
    count: usize,
    scroll: usize,
    loaded: bool,
    /// Scratch buffer for the driver_info syscall (avoids 5 KiB stack allocation).
    syscall_buf: [u8; MAX_ENTRIES * ENTRY_SIZE],
}

impl DriversTab {
    const fn new() -> Self {
        Self {
            entries: [DriverEntry {
                bus: 0,
                device: 0,
                function: 0,
                _reserved0: 0,
                vendor_id: 0,
                device_id: 0,
                class: 0,
                subclass: 0,
                prog_if: 0,
                revision: 0,
                state: 0,
                name: [0; 64],
                _reserved1: [0; 3],
            }; MAX_ENTRIES],
            count: 0,
            scroll: 0,
            loaded: false,
            syscall_buf: [0; MAX_ENTRIES * ENTRY_SIZE],
        }
    }

    fn load(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true;

        let mut count: u64 = 0;
        let ret = sys::driver_info(&mut self.syscall_buf, &mut count);
        if ret < 0 {
            // Syscall failed; leave count at 0.
            return;
        }
        let count = count as usize;
        self.count = count.min(MAX_ENTRIES);

        // Copy entries from flat buffer
        for i in 0..self.count {
            let src = &self.syscall_buf[i * ENTRY_SIZE..(i + 1) * ENTRY_SIZE];
            self.entries[i] = unsafe { core::ptr::read(src.as_ptr() as *const DriverEntry) };
        }
    }

    fn state_str(state: u8) -> &'static [u8] {
        match state {
            0 => b"detected ",
            1 => b"loaded   ",
            2 => b"OK       ",
            _ => b"?        ",
        }
    }

    fn class_str(class: u8, subclass: u8, prog_if: u8) -> &'static [u8] {
        match (class, subclass, prog_if) {
            (0x01, 0x01, _) => b"ATA      ",
            (0x01, 0x06, _) => b"AHCI     ",
            (0x02, 0x00, _) => b"Ethernet ",
            (0x03, _, _) => b"Display  ",
            (0x04, _, _) => b"Multimedia",
            (0x06, _, _) => b"Bridge   ",
            (0x0C, 0x03, 0x00) => b"UHCI     ",
            (0x0C, 0x03, 0x20) => b"EHCI     ",
            (0x0C, 0x05, _) => b"SMBus    ",
            _ => b"Unknown  ",
        }
    }

    pub fn get_count(&self) -> u64 {
        self.count as u64
    }

    pub fn handle_key(&mut self, key: i64) {
        self.load();
        match key {
            sys::KEY_UP => self.scroll = self.scroll.saturating_add(1),
            sys::KEY_DOWN => self.scroll = self.scroll.saturating_sub(1),
            sys::KEY_PGUP => self.scroll = self.scroll.saturating_add(16),
            sys::KEY_PGDN => self.scroll = self.scroll.saturating_sub(16),
            sys::KEY_HOME => self.scroll = usize::MAX / 4,
            sys::KEY_END => self.scroll = 0,
            _ => {}
        }
    }

    pub fn render(&mut self, screen: &Screen) {
        self.load();

        // Header row
        screen.row(1, ATTR_TITLE);
        screen.text(0, 1, b" drivers  PCI location  Vendor:Device  Class        Name                          State ", ATTR_TITLE);

        let height = (screen.rows as usize).saturating_sub(3).max(1);
        let total = self.count;
        self.scroll = self.scroll.min(total.saturating_sub(height));
        let first = total
            .saturating_sub(height)
            .saturating_sub(self.scroll)
            .min(total.saturating_sub(1));

        for visible in 0..height {
            let y = 2 + visible as u16;
            let idx = first + visible;
            if idx >= total {
                screen.row(y, ATTR_TEXT);
                continue;
            }

            let entry = &self.entries[idx];
            let attr = ATTR_TEXT;

            // PCI location: BB:DD.F
            let mut loc = [b' '; 8];
            let _ = append_u64(&mut loc, &mut 0, entry.bus as u64);
            loc[2] = b':';
            let _ = append_u64(&mut loc[3..], &mut 0, entry.device as u64);
            loc[5] = b'.';
            let _ = append_u64(&mut loc[6..], &mut 0, entry.function as u64);

            // Vendor:Device
            let mut vd = [b' '; 11];
            let _ = append(&mut vd, &mut 0, b"");
            // Format as XXXX:XXXX
            let mut vd_str = [b' '; 9];
            let mut pos = 0;
            for &nibble in &[
                ((entry.vendor_id >> 12) & 0xF) as u8,
                ((entry.vendor_id >> 8) & 0xF) as u8,
                ((entry.vendor_id >> 4) & 0xF) as u8,
                (entry.vendor_id & 0xF) as u8,
            ] {
                vd_str[pos] = if nibble < 10 {
                    b'0' + nibble
                } else {
                    b'A' + nibble - 10
                };
                pos += 1;
            }
            vd_str[4] = b':';
            pos = 5;
            for &nibble in &[
                ((entry.device_id >> 12) & 0xF) as u8,
                ((entry.device_id >> 8) & 0xF) as u8,
                ((entry.device_id >> 4) & 0xF) as u8,
                (entry.device_id & 0xF) as u8,
            ] {
                vd_str[pos] = if nibble < 10 {
                    b'0' + nibble
                } else {
                    b'A' + nibble - 10
                };
                pos += 1;
            }

            // Class
            let class_str = Self::class_str(entry.class, entry.subclass, entry.prog_if);

            // Name (trim trailing zeros)
            let name_len = entry.name.iter().position(|&b| b == 0).unwrap_or(64);
            let name = &entry.name[..name_len];

            // State
            let state_str = Self::state_str(entry.state);

            screen.row(y, attr);
            let mut x = screen.text(0, y, b" ", attr);
            x = screen.text(x, y, &loc, attr);
            x = screen.text(x, y, b"  ", attr);
            x = screen.text(x, y, &vd_str, attr);
            x = screen.text(x, y, b"  ", attr);
            x = screen.text(x, y, class_str, attr);
            x = screen.text(x, y, b"  ", attr);
            x = screen.text(x, y, name, attr);
            // Pad to align state column
            let used = x as usize;
            let target = 60usize;
            if used < target {
                for _ in used..target {
                    if x >= screen.cols {
                        break;
                    }
                    screen.cell(x, y, b' ', attr);
                    x = x.saturating_add(1);
                }
            }
            let _ = screen.text(x, y, state_str, attr);
        }

        // Status line
        let y = screen.rows.saturating_sub(1);
        screen.row(y, ATTR_INVERSE);
        let mut x = screen.text(0, y, b" ", ATTR_INVERSE);
        let mut count_buf = [b' '; 6];
        let mut count_len = 0;
        let _ = append_u64(&mut count_buf, &mut count_len, self.count as u64);
        x = screen.text(x, y, b" devices: ", ATTR_INVERSE);
        x = screen.text(x, y, &count_buf[..count_len], ATTR_INVERSE);
        let _ = screen.text(
            x,
            y,
            b"  Up/Down scroll  PgUp/PgDn page  Home/End jump  Esc: chat",
            ATTR_INVERSE,
        );
    }
}

static mut DRIVERS_TAB: DriversTab = DriversTab::new();

fn drivers_tab() -> &'static mut DriversTab {
    // SAFETY: single-threaded ring-3 process
    unsafe { &mut *core::ptr::addr_of_mut!(DRIVERS_TAB) }
}

pub fn init() {
    drivers_tab().load();
}

pub fn handle_key(key: i64) {
    drivers_tab().handle_key(key);
}

pub fn render(screen: &Screen) {
    drivers_tab().render(screen);
}

/// G4: render the drivers tab into a GPUI canvas (no VGA cells).
pub fn paint_gpui(
    canvas: &mut user_gpui::Canvas<'_>,
    bounds: user_gpui::Bounds<user_gpui::Pixels>,
) {
    use user_gpui::{Point, Rect, Size, px, text, widgets};
    drivers_tab().load();
    let this = drivers_tab();

    canvas.fill_rect(bounds, widgets::SUNKEN);
    let body_top = widgets::title_bar(
        canvas,
        bounds,
        widgets::Icon::Terminal,
        "Drivers",
        "READONLY",
    );

    // Header row under toolbar
    let header_y = body_top + widgets::PAD + 2;
    let header = "PCI location  Vendor:Device  Class        Name                          State";
    canvas.draw_text_sized(
        Point {
            x: px(bounds.origin.x.0 + widgets::PAD),
            y: px(header_y),
        },
        header,
        widgets::MUTED,
        widgets::SUNKEN,
        text::CAPTION_PX,
    );

    // List rows
    let row_h = text::LINE_HEIGHT;
    let top_px = header_y + 20;
    let max_rows =
        ((bounds.size.height.0 - top_px - widgets::BAR_H - widgets::GAP) / row_h).max(0) as usize;

    let total = this.count;
    let mut scroll = this.scroll;
    if scroll > total.saturating_sub(max_rows) {
        scroll = total.saturating_sub(max_rows);
    }
    let first = total
        .saturating_sub(max_rows)
        .saturating_sub(scroll)
        .min(total.saturating_sub(1));

    for visible in 0..max_rows {
        let idx = first + visible;
        if idx >= total {
            break;
        }
        let entry = &this.entries[idx];
        let y = top_px + (visible as i32) * row_h;

        // PCI location
        let mut loc = [0u8; 16];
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
        let mut vd = [0u8; 16];
        pos = 0;
        hex_byte(&mut vd, &mut pos, (entry.vendor_id >> 8) as u8);
        hex_byte(&mut vd, &mut pos, entry.vendor_id as u8);
        vd[pos] = b':';
        pos += 1;
        hex_byte(&mut vd, &mut pos, (entry.device_id >> 8) as u8);
        hex_byte(&mut vd, &mut pos, entry.device_id as u8);
        let vd_str = core::str::from_utf8(&vd[..pos]).unwrap_or("?");

        // Class
        let class_str = DriversTab::class_str(entry.class, entry.subclass, entry.prog_if);
        let class_str = core::str::from_utf8(class_str).unwrap_or("?");

        // Name
        let name_len = entry.name.iter().position(|&b| b == 0).unwrap_or(64);
        let name = core::str::from_utf8(&entry.name[..name_len]).unwrap_or("?");

        // State
        let state_str = core::str::from_utf8(DriversTab::state_str(entry.state)).unwrap_or("?");

        // Build line manually without alloc
        let mut line_buf = [b' '; 120];
        let mut line_len = 0usize;
        let _ = copy_bytes(&mut line_buf[line_len..], loc_str.as_bytes());
        line_len += loc_str.len();
        let _ = copy_bytes(&mut line_buf[line_len..], b"  ");
        line_len += 2;
        let _ = copy_bytes(&mut line_buf[line_len..], vd_str.as_bytes());
        line_len += vd_str.len();
        let _ = copy_bytes(&mut line_buf[line_len..], b"  ");
        line_len += 2;
        let _ = copy_bytes(&mut line_buf[line_len..], class_str.as_bytes());
        line_len += class_str.len();
        let _ = copy_bytes(&mut line_buf[line_len..], b"  ");
        line_len += 2;
        // Pad name to 30 chars
        let name_bytes = name.as_bytes();
        let name_display_len = name_bytes.len().min(30);
        let _ = copy_bytes(&mut line_buf[line_len..], &name_bytes[..name_display_len]);
        line_len += name_display_len;
        for _ in name_display_len..30 {
            if line_len < line_buf.len() {
                line_buf[line_len] = b' ';
                line_len += 1;
            }
        }
        let _ = copy_bytes(&mut line_buf[line_len..], b"  ");
        line_len += 2;
        let _ = copy_bytes(&mut line_buf[line_len..], state_str.as_bytes());
        line_len += state_str.len();
        let line = core::str::from_utf8(&line_buf[..line_len]).unwrap_or("?");
        let fg = if entry.state == 2 {
            widgets::TEXT
        } else {
            widgets::MUTED
        };
        canvas.draw_text_sized(
            Point {
                x: px(bounds.origin.x.0 + widgets::PAD),
                y: px(y),
            },
            line,
            fg,
            widgets::SUNKEN,
            text::BODY_PX,
        );
    }

    // Scrollbar
    widgets::scrollbar(
        canvas,
        Rect {
            origin: Point {
                x: bounds.origin.x,
                y: px(header_y),
            },
            size: Size {
                width: bounds.size.width,
                height: px(bounds.size.height.0 - header_y - widgets::BAR_H),
            },
        },
        total.max(1),
        max_rows.max(1),
        scroll,
    );
}

pub fn get_count() -> u64 {
    drivers_tab().get_count()
}

/// Load driver data for painting (called from presenter).
pub fn load_for_paint() {
    drivers_tab().load();
}

/// Get driver count for painting.
pub fn get_count_for_paint() -> u64 {
    drivers_tab().get_count()
}

/// Get scroll position for painting.
pub fn get_scroll_for_paint() -> usize {
    drivers_tab().scroll
}

/// Get driver entries for painting.
pub fn get_entries_for_paint() -> &'static [DriverEntry; MAX_ENTRIES] {
    &drivers_tab().entries
}

/// Get class string for painting.
pub fn class_str_for_paint(class: u8, subclass: u8, prog_if: u8) -> &'static [u8] {
    DriversTab::class_str(class, subclass, prog_if)
}

/// Get state string for painting.
pub fn state_str_for_paint(state: u8) -> &'static [u8] {
    DriversTab::state_str(state)
}
