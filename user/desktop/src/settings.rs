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

/// What the SSH server does, by the kernel's word.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ssh {
    Stopped,
    Running,
    /// This system did not bring it, or the kernel does not say.
    Unavailable,
}

impl Ssh {
    fn read(system: &mut impl System) -> Self {
        match system.sshd_state(sys::SSHD_QUERY) {
            sys::SSHD_STOPPED => Ssh::Stopped,
            sys::SSHD_RUNNING => Ssh::Running,
            _ => Ssh::Unavailable,
        }
    }
}

/// Most lines of the log that are kept.
pub const LOG_LINES: usize = 20;
/// Room for one read, and most reads in one turn: together, all that the kernel
/// keeps.
const LOG_READ: usize = 2048;
const LOG_BATCH: usize = 12;

const _: () = assert!(LOG_READ >= sys::KERNEL_LOG_RECORD_MAX);

pub type Line = Text<120>;

/// The last lines that the kernel wrote on its serial port. It does not say
/// when there is a new one, so it is asked.
pub struct Log {
    lines: [Line; LOG_LINES],
    count: usize,
    /// The number of the newest line, 0 before the first.
    last: u64,
}

impl Log {
    fn new() -> Self {
        Log {
            lines: [Text::new(); LOG_LINES],
            count: 0,
            last: 0,
        }
    }

    /// Oldest first.
    pub fn lines(&self) -> &[Line] {
        &self.lines[..self.count]
    }

    /// The number of the newest line.
    pub fn last(&self) -> u64 {
        self.last
    }

    /// Take the new lines, in at most [`LOG_BATCH`] reads.
    fn read(&mut self, system: &mut impl System) {
        for _ in 0..LOG_BATCH {
            let mut records = [0; LOG_READ];
            let written = system.kernel_log_read(self.last, &mut records);
            let written = usize::try_from(written).unwrap_or(0).min(LOG_READ);
            if !self.take(&records[..written]) {
                return;
            }
        }
    }

    /// Add the lines of these records. False when there was no newer one.
    fn take(&mut self, mut records: &[u8]) -> bool {
        let before = self.last;
        while let Some((header, rest)) = records.split_first_chunk::<{ sys::KERNEL_LOG_HEADER }>() {
            let [number @ .., len] = *header;
            let Some((text, rest)) = rest.split_at_checked(len.into()) else {
                break;
            };
            records = rest;
            let number = u64::from_le_bytes(number);
            if number > self.last {
                self.last = number;
                self.add(text);
            }
        }
        self.last != before
    }

    fn add(&mut self, text: &[u8]) {
        if self.count == LOG_LINES {
            self.lines.rotate_left(1);
            self.count -= 1;
        }
        let mut line = Line::new();
        for letter in core::str::from_utf8(text).unwrap_or("?").chars() {
            let letter = if letter.is_control() { ' ' } else { letter };
            // The end of a line that is too long is left out.
            if line.write_char(letter).is_err() {
                break;
            }
        }
        self.lines[self.count] = line;
        self.count += 1;
    }
}

/// The section and the switch of the log stay as they were when the window
/// closes, until the computer is turned off.
pub struct Settings {
    section: Section,
    ssh: Ssh,
    follow_log: bool,
    devices: Devices,
    log: Log,
}

impl Settings {
    pub(crate) fn new() -> Self {
        Settings {
            section: Section::Ssh,
            ssh: Ssh::Unavailable,
            follow_log: false,
            devices: Devices::new(),
            log: Log::new(),
        }
    }

    pub fn section(&self) -> Section {
        self.section
    }

    pub fn ssh(&self) -> Ssh {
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
        match section {
            Section::Ssh => self.ssh = Ssh::read(system),
            Section::Drivers => self.devices.read(system),
            Section::Logs => {}
        }
    }

    /// The switch of the section. The one of the SSH server shows what the
    /// kernel says afterwards. The error is the kernel's errno.
    pub(crate) fn toggle(&mut self, system: &mut impl System) -> Result<(), i64> {
        match self.section {
            Section::Ssh => {
                let answer = match self.ssh {
                    Ssh::Stopped => system.sshd_state(sys::SSHD_ENABLE),
                    Ssh::Running => system.sshd_state(sys::SSHD_DISABLE),
                    Ssh::Unavailable => return Ok(()),
                };
                self.ssh = Ssh::read(system);
                if answer < 0 {
                    return Err(answer);
                }
            }
            Section::Drivers => {}
            Section::Logs => self.follow_log = !self.follow_log,
        }
        Ok(())
    }

    /// One key, except Esc, which closes the window. The error is that of
    /// [`Self::toggle`].
    pub(crate) fn key(&mut self, system: &mut impl System, key: i64) -> Result<(), i64> {
        const SPACE: i64 = b' ' as i64;
        match key {
            sys::KEY_UP => self.show(system, self.section.moved(-1)),
            sys::KEY_DOWN => self.show(system, self.section.moved(1)),
            sys::KEY_ENTER | SPACE => return self.toggle(system),
            sys::KEY_PGUP => self.devices.first = self.devices.first.saturating_sub(PAGE),
            sys::KEY_PGDN => {
                let last = self.devices.count.saturating_sub(1);
                self.devices.first = (self.devices.first + PAGE).min(last);
            }
            _ => {}
        }
        Ok(())
    }

    /// Whether the section in sight shows something that changes by itself.
    pub(crate) fn is_live(&self) -> bool {
        match self.section {
            Section::Ssh => true,
            Section::Drivers => false,
            Section::Logs => self.follow_log,
        }
    }

    /// Ask the kernel for it again. True when it changed.
    pub(crate) fn refresh(&mut self, system: &mut impl System) -> bool {
        let before = (self.ssh, self.log.last);
        match self.section {
            Section::Ssh => self.ssh = Ssh::read(system),
            Section::Drivers => {}
            Section::Logs => self.log.read(system),
        }
        before != (self.ssh, self.log.last)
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

    fn record(number: u64, text: &str) -> Vec<u8> {
        [
            &number.to_le_bytes()[..],
            &[text.len() as u8],
            text.as_bytes(),
        ]
        .concat()
    }

    fn lines(log: &Log) -> Vec<&str> {
        log.lines().iter().map(Line::as_str).collect()
    }

    #[test]
    fn the_log_takes_each_line_once() {
        let mut log = Log::new();
        assert!(!log.take(&[]));
        assert!(log.take(&[record(1, "one"), record(2, "")].concat()));
        // Again, and then the next ones, after a gap.
        assert!(!log.take(&record(2, "again")));
        assert!(log.take(&[record(2, "again"), record(9, "a\tñ")].concat()));
        assert_eq!((lines(&log), log.last()), (vec!["one", "", "a ñ"], 9));
    }

    #[test]
    fn a_record_that_is_cut_is_left_out() {
        let mut log = Log::new();
        let records = [record(1, "one"), record(2, "two")].concat();
        for end in 0..records.len() {
            let mut log = Log::new();
            log.take(&records[..end]);
            assert_eq!(log.last(), u64::from(end >= 12));
        }
        assert!(log.take(&records));
        assert!(log.take(&[&record(3, "")[..8], &[1, 0xFF]].concat()));
        assert_eq!(lines(&log), ["one", "two", "?"]);
    }

    #[test]
    fn the_log_keeps_the_last_lines() {
        let mut log = Log::new();
        for number in 1..=30 {
            assert!(log.take(&record(number, &format!("n{number}"))));
        }
        assert_eq!(log.lines().len(), LOG_LINES);
        assert_eq!(log.lines()[0].as_str(), "n11");
        assert_eq!(log.lines()[LOG_LINES - 1].as_str(), "n30");
        log.take(&record(31, &"x".repeat(160)));
        assert_eq!(log.lines()[LOG_LINES - 1].as_str(), "x".repeat(120));
    }
}
