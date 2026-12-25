//! The table of PCI devices and the state of their drivers, as `driver_info`
//! (syscall 78) reports them. That is read once, when the program starts. What
//! the system does to get the missing ones (`driver_work`, 82) is read all the
//! time, and before one is stored this program asks the person.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

use mmpolicy::drivers::{MAX_RECORDS, RECORD_BYTES, Reason, Record, State, location_word};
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

    fn is_at(self, location: [u8; 3]) -> bool {
        self.0[..3] == location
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

/// Why a driver is refused, or the search stands still.
fn reason(reason: Reason) -> &'static str {
    match reason {
        Reason::None => "",
        Reason::NoAnswer => "the service does not answer yet",
        Reason::SignIn => "the session is not valid any more",
        Reason::Service => "the service has a problem",
        Reason::NoKey => "this system has no key to check drivers with",
        Reason::NoPlace => "the disk has no place for drivers",
        Reason::NoRoom => "no room for it on the disk",
        Reason::Disk => "the disk failed",
        Reason::Size => "its size is wrong",
        Reason::Revocations => "there is a newer list of withdrawn drivers",
        Reason::Other => "it is not the driver that was offered",
        Reason::Format => "it is not a driver package",
        Reason::Key => "signed with an unknown key",
        Reason::Signature => "its signature is wrong",
        Reason::System => "it is for another system",
        Reason::Device => "it is for another device",
        Reason::Revoked => "it was withdrawn",
        Reason::SetAside => "it failed here before",
        Reason::Old => "it is not newer than the one already here",
        Reason::Damaged => "it is damaged",
    }
}

/// How a missing driver comes along. Never that it works: none is loaded yet.
fn progress(record: &Record<'_>) -> Text<112> {
    let (name, build) = (record.name, record.build);
    let experimental = if record.experimental {
        " (experimental)"
    } else {
        ""
    };
    let why = reason(record.reason);
    match (record.state, record.reason) {
        (State::NotAsked, _) => Text::of(format_args!("no driver")),
        (State::Searching | State::Preparing, Reason::SignIn) => {
            Text::of(format_args!("search stopped: {why}"))
        }
        (State::Searching, Reason::None) => Text::of(format_args!("searching")),
        (State::Searching, _) => Text::of(format_args!("searching: {why}")),
        (State::Preparing, Reason::None) => Text::of(format_args!("being prepared")),
        (State::Preparing, _) => Text::of(format_args!("being prepared: {why}")),
        (State::Downloading, _) => Text::of(format_args!("downloading: {}%", record.percent)),
        (State::Checking, _) => Text::of(format_args!("checking")),
        (State::Waiting, Reason::None) => Text::of(format_args!("waiting for your approval")),
        (State::Waiting, _) => Text::of(format_args!("waiting for your approval: {why}")),
        (State::Stored, _) => Text::of(format_args!(
            "{name} {build}{experimental}: stored, not loaded"
        )),
        (State::Refused, _) => Text::of(format_args!("refused: {why}")),
        (State::Unsupported, _) if record.note.is_empty() => {
            Text::of(format_args!("not supported"))
        }
        (State::Unsupported, _) => Text::of(format_args!("not supported: {}", record.note)),
        (State::Declined, _) => Text::of(format_args!("{name} {build}: declined")),
    }
}

/// What the status bar asks, and about which device and build.
fn question(record: &Record<'_>) -> Option<Text<160>> {
    let (name, build) = (record.name, record.build);
    let channel = if record.experimental {
        "EXPERIMENTAL: nobody has seen it work on this device"
    } else {
        "channel stable"
    };
    match record.state {
        State::Waiting => Some(Text::of(format_args!(
            "Store the driver {name}, build {build}, {channel}?   Y: yes   N: no"
        ))),
        State::Declined => Some(Text::of(format_args!(
            "You declined {name}, build {build}.   Y: ask me again"
        ))),
        _ => None,
    }
}

/// A question on the screen. An answer is only about this.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Asked {
    location: [u8; 3],
    /// Of the record: another one if it is about anything else by now.
    revision: u64,
    state: State,
}

pub struct Drivers {
    records: [[u8; ENTRY_SIZE]; MAX_ENTRIES],
    count: usize,
    /// The records of `driver_work`, zero after the last one.
    work: [[u8; RECORD_BYTES]; MAX_RECORDS],
    working: usize,
    asked: Option<Asked>,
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
            work: [[0; RECORD_BYTES]; MAX_RECORDS],
            working: 0,
            asked: None,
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

    fn work(&self) -> impl Iterator<Item = Record<'_>> {
        self.work[..self.working].iter().filter_map(Record::decode)
    }

    /// Take a new answer of `driver_work`. True if anything changed.
    fn update(&mut self, work: &[[u8; RECORD_BYTES]; MAX_RECORDS], written: i64) -> bool {
        // An errno leaves the table as it was before anybody looked for them.
        let working = usize::try_from(written).map_or(0, |bytes| bytes / RECORD_BYTES);
        let working = working.min(MAX_RECORDS);
        if working == self.working && work[..working] == self.work[..working] {
            return false;
        }
        self.work = *work;
        self.working = working;
        true
    }

    /// The question to ask now: a driver that waits goes before one declined.
    fn to_ask(&self) -> Option<(Asked, Text<160>)> {
        let ask = |state: State| {
            let record = self.work().find(|record| record.state == state)?;
            let asked = Asked {
                location: record.location,
                revision: record.revision,
                state,
            };
            Some((asked, question(&record)?))
        };
        ask(State::Waiting).or_else(|| ask(State::Declined))
    }

    /// The answer that a key gives to what is on the screen.
    fn answer(&self, key: i32) -> Option<(Asked, bool)> {
        let asked = self.asked?;
        let yes = match u8::try_from(key).ok()? {
            b'y' | b'Y' => true,
            b'n' | b'N' if asked.state == State::Waiting => false,
            _ => return None,
        };
        Some((asked, yes))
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
            let work = self.work().find(|work| device.is_at(work.location));
            let progress = work
                .filter(|_| device.state() == STATE_MISSING)
                .map(|work| progress(&work));
            let state = progress
                .as_ref()
                .map_or(device.state_name(), |text| text.as_str());
            let texts = [
                location.as_str(),
                ids.as_str(),
                device.class(),
                device.name(),
                state,
            ];
            cells(canvas, y, texts, ink, ground, text::BODY_PX);
        }

        let table = row(HEADER_Y, width, height - HEADER_Y - widgets::BAR_H);
        widgets::scrollbar(canvas, table, self.count, self.fit, self.first);
        let whole = row(0, width, height);
        let question = self.to_ask();
        self.asked = question.as_ref().map(|(asked, _)| *asked);
        let summary = self.summary();
        match &question {
            Some((_, text)) => widgets::status_bar(canvas, whole, text.as_str(), summary.as_str()),
            None => widgets::status_bar(canvas, whole, summary.as_str(), ""),
        };
    }

    fn tick(&mut self) -> bool {
        let mut work = [[0; RECORD_BYTES]; MAX_RECORDS];
        let written = sys::driver_work(work.as_flattened_mut());
        self.update(&work, written)
    }

    fn key(&mut self, key: i32) -> bool {
        if let Some((asked, yes)) = self.answer(key) {
            // Refused if it is not what is being asked any more. The next
            // `tick` shows what became of it.
            let _ = sys::driver_answer(location_word(asked.location), asked.revision, yes);
            return false;
        }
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
            work: [[0; RECORD_BYTES]; MAX_RECORDS],
            working: 0,
            asked: None,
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

    fn work(state: State, reason: Reason, experimental: bool) -> [u8; RECORD_BYTES] {
        Record {
            location: [0, 0x1F, 2],
            state,
            reason,
            experimental,
            percent: 40,
            build: 17,
            revision: 3,
            name: "hda",
            note: "",
        }
        .encode()
    }

    fn tell(drivers: &mut Drivers, records: &[[u8; RECORD_BYTES]]) -> bool {
        let mut all = [[0; RECORD_BYTES]; MAX_RECORDS];
        all[..records.len()].copy_from_slice(records);
        drivers.update(&all, (records.len() * RECORD_BYTES) as i64)
    }

    #[test]
    fn no_state_says_that_a_driver_works() {
        let text = |state, why, experimental| {
            let bytes = work(state, why, experimental);
            progress(&Record::decode(&bytes).unwrap())
                .as_str()
                .to_owned()
        };
        let no = Reason::None;
        assert_eq!(text(State::NotAsked, no, false), "no driver");
        assert_eq!(text(State::Downloading, no, false), "downloading: 40%");
        assert_eq!(
            text(State::Stored, no, true),
            "hda 17 (experimental): stored, not loaded"
        );
        assert_eq!(
            text(State::Refused, Reason::Signature, false),
            "refused: its signature is wrong"
        );
        assert_eq!(
            text(State::Preparing, Reason::SignIn, false),
            "search stopped: the session is not valid any more"
        );
        assert_eq!(text(State::Unsupported, no, false), "not supported");
    }

    #[test]
    fn the_table_follows_the_search() {
        let mut one = drivers(&[STATE_MISSING]);
        let before = render(&mut one);
        assert!(tell(
            &mut one,
            &[work(State::Preparing, Reason::None, false)]
        ));
        assert!(!tell(
            &mut one,
            &[work(State::Preparing, Reason::None, false)]
        ));
        assert_ne!(render(&mut one), before);
        // A program that may not ask shows the plain table.
        assert!(one.update(&[[0; RECORD_BYTES]; MAX_RECORDS], -13));
        assert_eq!(render(&mut one), before);
        // Only a device without a driver has a search.
        let mut fine = drivers(&[STATE_OK]);
        let before = render(&mut fine);
        tell(&mut fine, &[work(State::Preparing, Reason::None, false)]);
        assert_eq!(render(&mut fine), before);
    }

    #[test]
    fn a_key_answers_only_the_question_on_the_screen() {
        let (y, n) = (i32::from(b'y'), i32::from(b'n'));
        let mut one = drivers(&[STATE_MISSING]);
        tell(&mut one, &[work(State::Waiting, Reason::None, true)]);
        assert!(one.answer(y).is_none(), "it is not on the screen yet");
        render(&mut one);
        let (asked, yes) = one.answer(y).unwrap();
        assert_eq!(
            (asked.location, asked.revision, yes),
            ([0, 0x1F, 2], 3, true)
        );
        // Another package with the same build came, and is not on the screen
        // yet: the answer is still about the one that is.
        let bytes = work(State::Waiting, Reason::None, true);
        let newer = Record {
            revision: 4,
            ..Record::decode(&bytes).unwrap()
        };
        assert!(tell(&mut one, &[newer.encode()]));
        assert_eq!(one.answer(y).unwrap().0.revision, 3);
        render(&mut one);
        assert_eq!(one.answer(y).unwrap().0.revision, 4);
        assert!(!one.answer(n).unwrap().1);
        assert!(one.answer(i32::from(b'x')).is_none());
        let (_, text) = one.to_ask().unwrap();
        assert_eq!(
            text.as_str(),
            "Store the driver hda, build 17, EXPERIMENTAL: nobody has seen it work \
             on this device?   Y: yes   N: no"
        );
        // A declined one can only be asked for again, after those that wait.
        let declined = work(State::Declined, Reason::None, false);
        tell(&mut one, &[declined]);
        render(&mut one);
        assert!(one.answer(y).unwrap().1 && one.answer(n).is_none());
        tell(
            &mut one,
            &[declined, work(State::Waiting, Reason::None, false)],
        );
        assert_eq!(one.to_ask().unwrap().0.state, State::Waiting);
        tell(&mut one, &[work(State::Stored, Reason::None, false)]);
        render(&mut one);
        assert!(one.answer(y).is_none());
    }
}
