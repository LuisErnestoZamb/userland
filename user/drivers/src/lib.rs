//! The table of PCI devices and the state of their drivers, as `driver_info`
//! (syscall 78) reports them. Read once, when the program starts.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

use mmpolicy::theme;
use user_app::{App, Text};
use user_gpui::text::{self, LINE_HEIGHT};
use user_gpui::{Canvas, Pixels, Point, Rect, Rgba, Size, px, widgets};
use userlib as sys;

const MAX_ENTRIES: usize = 64;
const ENTRY_SIZE: usize = sys::DRIVER_INFO_ENTRY_SIZE;

/// The columns: heading and distance from the left edge.
const COLUMNS: [(&str, i32); 5] = [
    ("PCI location", widgets::PAD),
    ("Vendor:Device", widgets::PAD + 120),
    ("Class", widgets::PAD + 250),
    ("Name", widgets::PAD + 360),
    ("State", widgets::PAD + 680),
];
const HEADER_Y: i32 = widgets::PAD;
const ROWS_Y: i32 = HEADER_Y + LINE_HEIGHT + 2;

/// `userlib::DriverState::Ok` and `Missing` on the wire.
const STATE_OK: u8 = 2;
const STATE_MISSING: u8 = 3;

/// One device: a view of its record in the answer of `driver_info`.
#[derive(Clone, Copy)]
struct Device<'a>(&'a [u8; ENTRY_SIZE]);

impl<'a> Device<'a> {
    fn location(self) -> Text<8> {
        let [bus, device, function, ..] = *self.0;
        Text::of(format_args!("{bus:02X}:{device:02X}.{function:X}"))
    }

    fn ids(self) -> Text<9> {
        let word = |at: usize| u16::from_le_bytes([self.0[at], self.0[at + 1]]);
        Text::of(format_args!("{:04X}:{:04X}", word(4), word(6)))
    }

    fn class(self) -> &'static str {
        match (self.0[8], self.0[9], self.0[10]) {
            (0x01, 0x01, _) => "ATA",
            (0x01, 0x06, _) => "AHCI",
            (0x02, 0x00, _) => "Ethernet",
            (0x03, _, _) => "Display",
            (0x04, _, _) => "Multimedia",
            (0x06, _, _) => "Bridge",
            (0x0C, 0x03, 0x00) => "UHCI",
            (0x0C, 0x03, 0x20) => "EHCI",
            (0x0C, 0x05, _) => "SMBus",
            _ => "Unknown",
        }
    }

    fn state(self) -> u8 {
        self.0[12]
    }

    fn state_name(self) -> &'static str {
        match self.state() {
            0 => "detected",
            1 => "loaded",
            STATE_OK => "OK",
            STATE_MISSING => "no driver",
            _ => "?",
        }
    }

    fn name(self) -> &'a str {
        let name = &self.0[13..77];
        let end = name.iter().position(|byte| *byte == 0);
        core::str::from_utf8(&name[..end.unwrap_or(name.len())]).unwrap_or("?")
    }
}

pub struct Drivers {
    records: [[u8; ENTRY_SIZE]; MAX_ENTRIES],
    count: usize,
    /// Why there is no table.
    errno: Option<i64>,
    /// The first row on the screen, and how many fit.
    first: usize,
    fit: usize,
}

impl Drivers {
    /// Ask the kernel for the table.
    pub fn read() -> Self {
        let mut drivers = Drivers {
            records: [[0; ENTRY_SIZE]; MAX_ENTRIES],
            count: 0,
            errno: None,
            first: 0,
            fit: 1,
        };
        let mut count = 0;
        let written = sys::driver_info(drivers.records.as_flattened_mut(), &mut count);
        match usize::try_from(written) {
            Ok(written) => drivers.count = (written / ENTRY_SIZE).min(MAX_ENTRIES),
            Err(_) => drivers.errno = Some(written),
        }
        drivers
    }

    fn devices(&self) -> impl Iterator<Item = Device<'_>> {
        self.records[..self.count].iter().map(Device)
    }

    fn last_first(&self) -> usize {
        self.count.saturating_sub(self.fit)
    }

    fn summary(&self) -> Text<64> {
        if let Some(errno) = self.errno {
            return Text::of(format_args!("Cannot read the devices: error {errno}"));
        }
        let without = self.devices().filter(|d| d.state() == STATE_MISSING);
        Text::of(format_args!(
            "Devices: {}   Without driver: {}",
            self.count,
            without.count()
        ))
    }
}

fn row(y: i32, width: i32, height: i32) -> Rect<Pixels> {
    Rect {
        origin: Point { x: px(0), y: px(y) },
        size: Size {
            width: px(width),
            height: px(height),
        },
    }
}

/// Paint one line of the table over its ground.
fn cells(canvas: &mut Canvas<'_>, y: i32, texts: [&str; 5], ink: Rgba, ground: Rgba, size: u8) {
    for ((_, x), text) in COLUMNS.into_iter().zip(texts) {
        let at = Point {
            x: px(x),
            y: px(y + 2),
        };
        canvas.draw_text_sized(at, text, ink, ground, size);
    }
}

impl App for Drivers {
    fn paint(&mut self, canvas: &mut Canvas<'_>) {
        let (width, height) = (canvas.size().width.0, canvas.size().height.0);
        let room = height - ROWS_Y - widgets::BAR_H - widgets::GAP;
        self.fit = (room / LINE_HEIGHT).max(1) as usize;
        self.first = self.first.min(self.last_first());

        canvas.fill_rect(row(0, width, height), widgets::SUNKEN);
        canvas.fill_rect(row(HEADER_Y, width, LINE_HEIGHT), widgets::PANEL);
        canvas.fill_rect(row(HEADER_Y + LINE_HEIGHT - 1, width, 1), widgets::BORDER);
        let headings = COLUMNS.map(|(heading, _)| heading);
        let (ink, ground) = (widgets::MUTED, widgets::PANEL);
        cells(canvas, HEADER_Y, headings, ink, ground, text::CAPTION_PX);

        for (at, device) in self.devices().skip(self.first).take(self.fit).enumerate() {
            let y = ROWS_Y + at as i32 * LINE_HEIGHT;
            let ground = if at % 2 == 0 {
                widgets::SUNKEN
            } else {
                Rgba::from_rgb(theme::blend(theme::SURFACE_SUNKEN, theme::PANEL, 10))
            };
            canvas.fill_rect(row(y, width, LINE_HEIGHT), ground);
            let ink = if device.state() == STATE_OK {
                widgets::TEXT
            } else {
                widgets::MUTED
            };
            let (location, ids) = (device.location(), device.ids());
            let texts = [
                location.as_str(),
                ids.as_str(),
                device.class(),
                device.name(),
                device.state_name(),
            ];
            cells(canvas, y, texts, ink, ground, text::BODY_PX);
        }

        let table = row(HEADER_Y, width, height - HEADER_Y - widgets::BAR_H);
        widgets::scrollbar(canvas, table, self.count, self.fit, self.first);
        let whole = row(0, width, height);
        widgets::status_bar(canvas, whole, self.summary().as_str(), "");
    }

    fn key(&mut self, key: i32) -> bool {
        let first = match i64::from(key) {
            sys::KEY_UP => self.first.saturating_sub(1),
            sys::KEY_DOWN => self.first + 1,
            sys::KEY_PGUP => self.first.saturating_sub(self.fit),
            sys::KEY_PGDN => self.first + self.fit,
            sys::KEY_HOME => 0,
            sys::KEY_END => usize::MAX,
            _ => return false,
        };
        let first = first.min(self.last_first());
        core::mem::replace(&mut self.first, first) != first
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(state: u8, name: &str) -> [u8; ENTRY_SIZE] {
        let mut bytes = [0; ENTRY_SIZE];
        bytes[..12].copy_from_slice(&[0, 0x1F, 2, 0, 0x86, 0x80, 0xC4, 0x27, 1, 1, 0x8F, 2]);
        bytes[12] = state;
        bytes[13..13 + name.len()].copy_from_slice(name.as_bytes());
        bytes
    }

    fn drivers(states: &[u8]) -> Drivers {
        let mut drivers = Drivers {
            records: [[0; ENTRY_SIZE]; MAX_ENTRIES],
            count: states.len(),
            errno: None,
            first: 0,
            fit: 1,
        };
        for (slot, state) in drivers.records.iter_mut().zip(states) {
            *slot = record(*state, "Disk controller");
        }
        drivers
    }

    fn render(drivers: &mut Drivers) -> Vec<u32> {
        let mut pixels = vec![0x00FF_00FF; 1272 * 726];
        let size = Size {
            width: px(1272),
            height: px(726),
        };
        drivers.paint(&mut Canvas::new(&mut pixels, size));
        assert!(!pixels.contains(&0x00FF_00FF));
        pixels
    }

    #[test]
    fn a_record_reads_as_the_table_shows_it() {
        let bytes = record(3, "Disk controller");
        let device = Device(&bytes);
        assert_eq!(device.location().as_str(), "00:1F.2");
        assert_eq!(device.ids().as_str(), "8086:27C4");
        assert_eq!((device.class(), device.state_name()), ("ATA", "no driver"));
        assert_eq!(device.name(), "Disk controller");
        // A name that fills the field, and one that is not text.
        assert_eq!(Device(&record(0, &"x".repeat(64))).name(), "x".repeat(64));
        let mut bad = bytes;
        bad[13] = 0xFF;
        assert_eq!(Device(&bad).name(), "?");
    }

    #[test]
    fn the_status_bar_counts_the_devices_and_those_without_driver() {
        let some = drivers(&[2, 3, 0, 3, 1]);
        assert_eq!(some.summary().as_str(), "Devices: 5   Without driver: 2");
        let mut none = drivers(&[]);
        none.errno = Some(-2);
        assert_eq!(none.summary().as_str(), "Cannot read the devices: error -2");
        assert_ne!(render(&mut none), render(&mut drivers(&[])));
    }

    #[test]
    fn scrolling_stops_at_both_ends() {
        let mut all = drivers(&[2; MAX_ENTRIES]);
        render(&mut all);
        assert!(all.fit < MAX_ENTRIES);
        let last = MAX_ENTRIES - all.fit;
        let press = |all: &mut Drivers, key: i64| (all.key(key as i32), all.first);
        assert_eq!(press(&mut all, sys::KEY_UP), (false, 0));
        assert_eq!(press(&mut all, sys::KEY_DOWN), (true, 1));
        assert_eq!(press(&mut all, sys::KEY_END), (true, last));
        assert_eq!(press(&mut all, sys::KEY_PGDN), (false, last));
        assert_eq!(press(&mut all, sys::KEY_HOME), (true, 0));
        assert_eq!(press(&mut all, i64::from(b'x')), (false, 0));
        // Everything fits: nothing to scroll.
        let mut few = drivers(&[2; 3]);
        render(&mut few);
        assert_eq!(press(&mut few, sys::KEY_END), (false, 0));
    }
}
