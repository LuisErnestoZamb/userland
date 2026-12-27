//! What the settings window knows: its sections, its switches, the devices and
//! the last lines of the log. How it looks is in [`crate::view::settings`].

use core::fmt::Write;

use user_app::Text;
use userlib as sys;

use crate::shell::System;

/// The entries of the menu at the left.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Section {
    Ssh,
    Drivers,
    Logs,
}

impl Section {
    /// Top to bottom.
    pub const ALL: [Section; 3] = [Section::Ssh, Section::Drivers, Section::Logs];

    pub fn title(self) -> &'static str {
        match self {
            Section::Ssh => "SSH server",
            Section::Drivers => "Drivers",
            Section::Logs => "Logs",
        }
    }

    /// The one `step` entries below, or the last one there is.
    fn moved(self, step: isize) -> Self {
        let at = (self as usize).saturating_add_signed(step);
        Self::ALL[at.min(Self::ALL.len() - 1)]
    }
}

/// What was under a click in the window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    Section(Section),
    /// The switch of the section on the right.
    Switch,
    Close,
    /// A part of the window that does nothing.
    Inside,
}

const MAX_DEVICES: usize = 64;
const NAME_CAP: usize = 40;

/// One device of `driver_info`.
#[derive(Clone, Copy, Default)]
pub struct Device {
    vendor: u16,
    product: u16,
    state: u8,
    name: Text<NAME_CAP>,
}

impl Device {
    fn parse(entry: &[u8; sys::DRIVER_INFO_ENTRY_SIZE]) -> Self {
        let word = |at: usize| u16::from_le_bytes([entry[at], entry[at + 1]]);
        Device {
            vendor: word(4),
            product: word(6),
            state: entry[12],
            name: plain(&entry[13..77]),
        }
    }

    pub fn name(&self) -> &str {
        self.name.as_str()
    }

    pub fn ids(&self) -> Text<9> {
        Text::of(format_args!("{:04X}:{:04X}", self.vendor, self.product))
    }

    pub fn state(&self) -> &'static str {
        match self.state {
            0 => "detectado",
            1 => "cargado",
            2 => "funciona",
            3 => "sin driver",
            _ => "?",
        }
    }
}

/// The printable text of a field that ends at its first zero.
pub(crate) fn plain<const N: usize>(bytes: &[u8]) -> Text<N> {
    let mut text = Text::new();
    for byte in bytes.iter().take_while(|byte| **byte != 0) {
        let printable = byte.is_ascii_graphic() || *byte == b' ';
        let letter = if printable { char::from(*byte) } else { '?' };
        if text.write_char(letter).is_err() {
            break;
        }
    }
    text
}

/// The devices, read each time the section is opened.
pub struct Devices {
    list: [Device; MAX_DEVICES],
    count: usize,
    errno: Option<i64>,
    /// The first row on the screen.
    first: usize,
}

impl Devices {
    fn new() -> Self {
        Devices {
            list: [Device::default(); MAX_DEVICES],
            count: 0,
            errno: None,
            first: 0,
        }
    }

    fn read(&mut self, system: &mut impl System) {
        let mut entries = [[0; sys::DRIVER_INFO_ENTRY_SIZE]; MAX_DEVICES];
        let written = system.driver_info(entries.as_flattened_mut());
        self.first = 0;
        self.count = 0;
        self.errno = (written < 0).then_some(written);
        let count = usize::try_from(written).unwrap_or(0) / sys::DRIVER_INFO_ENTRY_SIZE;
        for (device, entry) in self.list.iter_mut().zip(&entries[..count.min(MAX_DEVICES)]) {
            *device = Device::parse(entry);
            self.count += 1;
        }
    }

    pub fn errno(&self) -> Option<i64> {
        self.errno
    }

    pub fn all(&self) -> &[Device] {
        &self.list[..self.count]
    }

    /// The first row to show when `fit` of them fit.
    pub fn first(&self, fit: usize) -> usize {
        self.first.min(self.count.saturating_sub(fit))
    }
}

/// Most lines of the log that are kept.
pub const LOG_LINES: usize = 20;
/// Most records read in one turn, each a sector of the disk.
const LOG_BATCH: usize = 8;
/// `kernel/src/logdisk.rs`: the magic at 0, the number at 8, a tag of the boot
/// at 10, the time at 16 and the text at 24.
const RECORD_MAGIC: &[u8; 8] = b"RLOGv1\0\0";
const RECORD_TEXT: core::ops::Range<usize> = 24..136;

pub type Line = Text<88>;

/// The log that the kernel keeps on a disk prepared for it. The kernel does
/// not say when there is a new record, so it is asked.
pub struct Log {
    lines: [Line; LOG_LINES],
    count: usize,
    /// The number of the next record.
    next: u16,
    /// The tag of this boot. Behind its last record are those of older ones.
    boot: Option<u16>,
}

impl Log {
    fn new() -> Self {
        Log {
            lines: [Text::new(); LOG_LINES],
            count: 0,
            next: 0,
            boot: None,
        }
    }

    /// Oldest first; empty when this system keeps no log.
    pub fn lines(&self) -> &[Line] {
        &self.lines[..self.count]
    }

    /// The number of the next record.
    pub fn next(&self) -> u16 {
        self.next
    }

    /// Take the new records, at most [`LOG_BATCH`]. True if there may be more.
    fn read(&mut self, system: &mut impl System) -> bool {
        for _ in 0..LOG_BATCH {
            let mut record = [0; 512];
            if system.log_read(self.next.into(), &mut record) < 0 || !self.take(&record) {
                return false;
            }
        }
        true
    }

    /// Add a record, if it is the next one of this boot.
    fn take(&mut self, record: &[u8; 512]) -> bool {
        let word = |at: usize| u16::from_le_bytes([record[at], record[at + 1]]);
        let boot = word(10);
        if &record[..8] != RECORD_MAGIC
            || word(8) != self.next
            || self.boot.is_some_and(|this| this != boot)
        {
            return false;
        }
        self.boot = Some(boot);
        self.next += 1;
        let mut time = [0; 8];
        time.copy_from_slice(&record[16..24]);
        let ms = u64::from_le_bytes(time);
        let text: Text<{ RECORD_TEXT.end - RECORD_TEXT.start }> = plain(&record[RECORD_TEXT]);
        let line = Text::of(format_args!(
            "{}.{:03}  {}",
            ms / 1000,
            ms % 1000,
            text.as_str()
        ));
        if self.count == LOG_LINES {
            self.lines.rotate_left(1);
            self.count -= 1;
        }
        self.lines[self.count] = line;
        self.count += 1;
        true
    }
}

/// The switches stay as they were when the window closes, until the computer
/// is turned off.
pub struct Settings {
    section: Section,
    /// Only what the person chose: there is no system call to start or stop
    /// the SSH server.
    ssh: bool,
    follow_log: bool,
    devices: Devices,
    log: Log,
}

impl Settings {
    pub(crate) fn new() -> Self {
        Settings {
            section: Section::Ssh,
            ssh: false,
            follow_log: false,
            devices: Devices::new(),
            log: Log::new(),
        }
    }

    pub fn section(&self) -> Section {
        self.section
    }

    pub fn ssh(&self) -> bool {
        self.ssh
    }

    pub fn follow_log(&self) -> bool {
        self.follow_log
    }

    pub fn devices(&self) -> &Devices {
        &self.devices
    }

    pub fn log(&self) -> &Log {
        &self.log
    }

    pub(crate) fn show(&mut self, system: &mut impl System, section: Section) {
        self.section = section;
        if section == Section::Drivers {
            self.devices.read(system);
        }
    }

    pub(crate) fn toggle(&mut self) {
        match self.section {
            Section::Ssh => self.ssh = !self.ssh,
            Section::Drivers => {}
            Section::Logs => self.follow_log = !self.follow_log,
        }
    }

    /// One key, except Esc, which closes the window.
    pub(crate) fn key(&mut self, system: &mut impl System, key: i64) {
        const SPACE: i64 = b' ' as i64;
        match key {
            sys::KEY_UP => self.show(system, self.section.moved(-1)),
            sys::KEY_DOWN => self.show(system, self.section.moved(1)),
            sys::KEY_ENTER | SPACE => self.toggle(),
            sys::KEY_PGUP => self.devices.first = self.devices.first.saturating_sub(PAGE),
            sys::KEY_PGDN => {
                let last = self.devices.count.saturating_sub(1);
                self.devices.first = (self.devices.first + PAGE).min(last);
            }
            _ => {}
        }
    }

    pub(crate) fn wants_log(&self) -> bool {
        self.section == Section::Logs && self.follow_log
    }

    pub(crate) fn read_log(&mut self, system: &mut impl System) -> bool {
        self.log.read(system)
    }
}

/// How many devices a page key goes on.
const PAGE: usize = 8;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sections_are_these_in_this_order() {
        let titles = Section::ALL.map(Section::title);
        assert_eq!(titles, ["SSH server", "Drivers", "Logs"]);
        assert_eq!(Section::Ssh.moved(-1), Section::Ssh);
        assert_eq!(Section::Ssh.moved(1), Section::Drivers);
        assert_eq!(Section::Logs.moved(1), Section::Logs);
    }

    #[test]
    fn a_device_is_read_from_its_entry() {
        let mut entry = [0; sys::DRIVER_INFO_ENTRY_SIZE];
        entry[4..8].copy_from_slice(&[0x86, 0x80, 0xC4, 0x27]);
        entry[12] = 3;
        entry[13..17].copy_from_slice(b"SA\x01A");
        let device = Device::parse(&entry);
        assert_eq!(device.ids().as_str(), "8086:27C4");
        assert_eq!((device.name(), device.state()), ("SA?A", "sin driver"));
    }

    fn record(number: u16, boot: u16, text: &str) -> [u8; 512] {
        let mut record = [0; 512];
        record[..8].copy_from_slice(RECORD_MAGIC);
        record[8..10].copy_from_slice(&number.to_le_bytes());
        record[10..12].copy_from_slice(&boot.to_le_bytes());
        record[16..24].copy_from_slice(&1_002u64.to_le_bytes());
        record[24..24 + text.len()].copy_from_slice(text.as_bytes());
        record
    }

    #[test]
    fn the_log_stops_at_the_records_of_an_older_boot() {
        let mut log = Log::new();
        assert!(!log.take(&[0; 512]));
        assert!(log.take(&record(0, 7, "one")) && log.take(&record(1, 7, "two")));
        assert!(!log.take(&record(2, 6, "old")) && !log.take(&record(1, 7, "again")));
        let lines: Vec<_> = log.lines().iter().map(Line::as_str).collect();
        assert_eq!(lines, ["1.002  one", "1.002  two"]);
    }

    #[test]
    fn the_log_keeps_the_last_lines() {
        let mut log = Log::new();
        for number in 0..30 {
            assert!(log.take(&record(number, 7, &format!("n{number}"))));
        }
        assert_eq!(log.lines().len(), LOG_LINES);
        assert_eq!(log.lines()[0].as_str(), "1.002  n10");
        assert_eq!(log.lines()[LOG_LINES - 1].as_str(), "1.002  n29");
    }
}
