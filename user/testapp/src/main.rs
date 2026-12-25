//! TESTAPP.ELF: what the test lanes prove from inside a tab. It is never on
//! the image for people.
//!
//! It opens `/NOTES.TXT` and shows its first line. The keys, by their name in
//! QEMU's `sendkey`:
//!
//! | Key | `sendkey` | What it does | Line on the serial port |
//! |---|---|---|---|
//! | printable | `a`, `spc`, … | inserts it after what was typed so far, before the text that the file had | — |
//! | Enter | `ret` | saves `/NOTES.TXT` and reads it again | `testapp: saved /NOTES.TXT readback=ok` |
//! | Home | `home` | writes `/NOTES.TXT` and leaves it open | `testapp: left open /NOTES.TXT` |
//! | Left | `left` | drops what was typed and saves the shorter file (`O_TRUNC`) | `testapp: shortened /NOTES.TXT readback=ok` |
//! | Up | `up` | renames `/HELLO.TXT` over `/DOC/README.TXT` | `testapp: renamed /HELLO.TXT to /DOC/README.TXT` |
//! | Down | `down` | deletes `/DOC/README.TXT` | `testapp: deleted /DOC/README.TXT` |
//! | Right | `right` | opens a TCP connection to 10.0.2.2:80 and closes it | `testapp: tcp 10.0.2.2:80 connected` |
//! | End | `end` | the same, asks for TLS on it, and answers nothing meanwhile | `testapp: tls start`, `testapp: tls errno=<n>` |
//! | PgDn | `pgdn` | computes for 5 s without a system call, and answers nothing | `testapp: cpu loop start`, `testapp: cpu loop end` |
//! | PgUp | `pgup` | sleeps 10 s in one `clock_sleep`, and answers nothing | `testapp: sleep start`, `testapp: sleep end` |
//! | Backspace | `backspace` | starts DRIVERS, ends it 0.2 s later and ends itself, with an error | `testapp: abandoned errno=0` |
//! | Delete | `delete` | writes to address 0 | `testapp: page fault now` |
//!
//! The desktop ends a program that does not answer in 2 s, so the end line of
//! PgDn or PgUp comes only if nobody leaves the tab before.
//!
//! Left proves something only when the saved file has typed text in it: type,
//! press Enter, then Left. Otherwise it changes nothing and says
//! `testapp: nothing to shorten in /NOTES.TXT`. If the file could not be read
//! whole at the start, Enter and Left save nothing and say
//! `testapp: not saving /NOTES.TXT, it was not read whole`.
//!
//! Printable keys and Enter also work on the serial port. When something fails
//! the line ends in ` errno=<n>`, or in `readback=differs`. After a save that
//! is not on a disk comes `testapp: files are only in memory`. `/DOC` always
//! exists: the kernel creates it, and has no call to create a directory.

#![no_std]
#![no_main]
#![deny(unsafe_op_in_unsafe_fn)]

use user_app::{App, Text};
use user_gpui::text::{BODY_PX, LINE_HEIGHT, TITLE_PX};
use user_gpui::{Canvas, Pixels, Point, Rgba, px, widgets};
use user_testapp::Notes;
use userlib as sys;

#[cfg(target_os = "none")]
core::arch::global_asm!(include_str!("../start.S"), options(att_syntax));

const NOTES: &str = "/NOTES.TXT";
const HELLO: &str = "/HELLO.TXT";
const README: &str = "/DOC/README.TXT";
const HOST: [u8; 4] = [10, 0, 2, 2];
const PORT: u16 = 80;

const CPU_MS: i64 = 5_000;
const SLEEP_NS: i64 = 10_000_000_000;
/// Until a program that was just started waits for the disk.
const STARTED_NS: i64 = 200_000_000;

type Line = Text<96>;

struct TestApp {
    notes: Notes,
    /// The last line sent to the serial port.
    status: Line,
}

/// A negative answer of the kernel as an error.
fn check(result: i64) -> Result<i64, i64> {
    if result < 0 { Err(result) } else { Ok(result) }
}

/// Read a file through a descriptor of its own, piece by piece.
fn read(path: &str, mut each: impl FnMut(&[u8])) -> Result<(), i64> {
    let fd = check(sys::fs_open(path.as_bytes(), sys::O_RDONLY))?;
    let mut piece = [0; 512];
    let result = loop {
        match check(sys::fs_read(fd, &mut piece)) {
            Ok(0) => break Ok(()),
            Ok(count) => each(&piece[..(count as usize).min(piece.len())]),
            Err(errno) => break Err(errno),
        }
    };
    let _ = sys::fs_close(fd);
    result
}

/// Replace what a file has, and leave it open.
fn write_open(path: &str, bytes: &[u8]) -> Result<i64, i64> {
    let flags = sys::O_WRONLY | sys::O_CREAT | sys::O_TRUNC;
    let fd = check(sys::fs_open(path.as_bytes(), flags))?;
    let mut left = bytes;
    while !left.is_empty() {
        match sys::fs_write(fd, left) {
            count @ 1.. => left = left.get(count as usize..).unwrap_or(&[]),
            refused => {
                let _ = sys::fs_close(fd);
                return Err(refused);
            }
        }
    }
    Ok(fd)
}

/// Replace a file; true when it is on a disk.
fn write(path: &str, bytes: &[u8]) -> Result<bool, i64> {
    let fd = write_open(path, bytes)?;
    let mut stat = [0; sys::STAT_LEN];
    let known = sys::fs_stat(fd, &mut stat) == sys::STAT_LEN as i64;
    let temporary = known && stat[9] & sys::STAT_TEMPORARY != 0;
    match sys::fs_close(fd) {
        // The disk refused it; the file is right, in memory.
        sys::EIO => Ok(false),
        result => check(result).map(|_| !temporary),
    }
}

impl TestApp {
    fn open() -> Self {
        let mut app = TestApp {
            notes: Notes::default(),
            status: Line::new(),
        };
        if let Err(errno) = read(NOTES, |piece| app.notes.load(piece)) {
            app.notes.set_incomplete();
            app.say(format_args!("testapp: cannot read {NOTES} errno={errno}"));
        }
        app
    }

    fn say(&mut self, line: core::fmt::Arguments<'_>) {
        self.status = Line::of(line);
        // In one write, so that nothing of the kernel's gets inside.
        sys::write_str(Text::<97>::of(format_args!("{}\n", self.status.as_str())).as_str());
    }

    fn save(&mut self, done: &str) {
        if self.notes.is_incomplete() {
            return self.say(format_args!(
                "testapp: not saving {NOTES}, it was not read whole"
            ));
        }
        let bytes = self.notes.bytes();
        let mut compared = 0;
        let mut same = true;
        let result = write(NOTES, bytes).and_then(|on_disk| {
            read(NOTES, |piece| {
                same &= bytes[compared.min(bytes.len())..].starts_with(piece);
                compared += piece.len();
            })
            .map(|()| on_disk)
        });
        same &= compared == bytes.len();
        self.notes.set_saved(same && result.is_ok());
        match result {
            Ok(on_disk) => {
                let readback = if same { "ok" } else { "differs" };
                self.say(format_args!("testapp: {done} {NOTES} readback={readback}"));
                if !on_disk {
                    sys::write_str("testapp: files are only in memory\n");
                }
            }
            Err(errno) => self.say(format_args!("testapp: {done} {NOTES} errno={errno}")),
        }
    }

    /// The kernel saves it when the program ends.
    fn leave_open(&mut self) {
        if self.notes.is_incomplete() {
            return self.say(format_args!(
                "testapp: not saving {NOTES}, it was not read whole"
            ));
        }
        match write_open(NOTES, self.notes.bytes()) {
            Ok(_) => self.say(format_args!("testapp: left open {NOTES}")),
            Err(errno) => self.say(format_args!("testapp: left open {NOTES} errno={errno}")),
        }
    }

    fn rename(&mut self) {
        match sys::fs_rename(HELLO.as_bytes(), README.as_bytes()) {
            0 => self.say(format_args!("testapp: renamed {HELLO} to {README}")),
            errno => self.say(format_args!(
                "testapp: renamed {HELLO} to {README} errno={errno}"
            )),
        }
    }

    fn delete(&mut self) {
        match sys::fs_unlink(README.as_bytes()) {
            0 => self.say(format_args!("testapp: deleted {README}")),
            errno => self.say(format_args!("testapp: deleted {README} errno={errno}")),
        }
    }

    fn connect(&mut self) {
        match sys::sock_connect(&HOST, PORT) {
            handle @ 0.. => {
                let _ = sys::sock_close(handle);
                self.say(format_args!("testapp: tcp 10.0.2.2:{PORT} connected"));
            }
            errno => self.say(format_args!("testapp: tcp 10.0.2.2:{PORT} errno={errno}")),
        }
    }
}

impl TestApp {
    /// The lane's server accepts and never says a word.
    fn secure(&mut self) {
        let handle = sys::sock_connect(&HOST, PORT);
        if handle < 0 {
            return self.say(format_args!("testapp: tls errno={handle}"));
        }
        self.say(format_args!("testapp: tls start"));
        let answer = sys::tls_upgrade(handle, b"github.com");
        let _ = sys::sock_close(handle);
        self.say(format_args!("testapp: tls errno={answer}"));
    }
}

/// Keep the processor for [`CPU_MS`], asking for the time only now and then.
fn compute() {
    let start = sys::time();
    let mut value = 1u64;
    // The count ends it if the clock does not go on.
    for _ in 0..100_000u32 {
        for _ in 0..100_000u32 {
            value = core::hint::black_box(
                value
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1),
            );
        }
        let now = sys::time();
        if now < 0 || now - start >= CPU_MS {
            return;
        }
    }
}

fn page_fault() -> ! {
    // SAFETY: this is the fault the lane asks for. One store to address 0,
    // which is never mapped in a process, through a register: Rust forms no
    // null reference and no memory changes. The kernel ends the process there.
    unsafe {
        core::arch::asm!("mov byte ptr [{at}], 1", at = in(reg) 0u64, options(nostack));
    }
    sys::exit(1)
}

/// End a program while it loads, and end before it has noticed: nobody is left
/// to wait for it.
fn abandon_a_program() -> ! {
    const PATH: &[u8] = b"/APPS/DRIVERS.ELF";
    let pid = sys::spawn_path(PATH, b"DRIVERS\0");
    let _ = sys::clock_sleep_until(sys::clock_monotonic_ns().saturating_add(STARTED_NS));
    let killed = if pid > 0 { sys::kill(pid as u32) } else { pid };
    sys::write_str(Text::<97>::of(format_args!("testapp: abandoned errno={killed}\n")).as_str());
    sys::exit(1)
}

impl App for TestApp {
    fn paint(&mut self, canvas: &mut Canvas<'_>) {
        canvas.clear(widgets::SUNKEN);
        let mut line = |row: i32, text: &str, ink: Rgba, size: u8| {
            let at = Point::<Pixels> {
                x: px(widgets::PAD),
                y: px(widgets::PAD + row * LINE_HEIGHT),
            };
            canvas.draw_text_sized(at, text, ink, widgets::SUNKEN, size);
        };
        line(0, "Test program", widgets::TEXT, TITLE_PX);
        line(2, self.notes.first_line(), widgets::TEXT, BODY_PX);
        line(4, self.status.as_str(), widgets::MUTED, BODY_PX);
    }

    fn key(&mut self, key: i32) -> bool {
        match i64::from(key) {
            sys::KEY_ENTER => self.save("saved"),
            sys::KEY_HOME => self.leave_open(),
            sys::KEY_LEFT => {
                if self.notes.is_incomplete() || self.notes.shorten() {
                    self.save("shortened");
                } else {
                    self.say(format_args!("testapp: nothing to shorten in {NOTES}"));
                }
            }
            sys::KEY_UP => self.rename(),
            sys::KEY_DOWN => self.delete(),
            sys::KEY_RIGHT => self.connect(),
            sys::KEY_END => self.secure(),
            sys::KEY_PGDN => {
                self.say(format_args!("testapp: cpu loop start"));
                compute();
                self.say(format_args!("testapp: cpu loop end"));
            }
            sys::KEY_PGUP => {
                self.say(format_args!("testapp: sleep start"));
                let deadline = sys::clock_monotonic_ns().saturating_add(SLEEP_NS);
                match sys::clock_sleep_until(deadline) {
                    0 => self.say(format_args!("testapp: sleep end")),
                    errno => self.say(format_args!("testapp: sleep end errno={errno}")),
                }
            }
            sys::KEY_BACKSPACE => abandon_a_program(),
            sys::KEY_DELETE => {
                self.say(format_args!("testapp: page fault now"));
                page_fault()
            }
            printable @ 0x20..=0x7E => return self.notes.insert(printable as u8),
            _ => return false,
        }
        true
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn main() -> ! {
    user_app::run(TestApp::open())
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    user_app::panicked("user-testapp", info)
}
