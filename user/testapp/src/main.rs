//! TESTAPP.ELF: what the test lanes prove from inside a tab. It is never on
//! the image for people.
//!
//! It opens `NOTES.TXT` of its own files, `/APP/<name>`, and shows its first
//! line; a new one begins with "reemplazo user editor". The keys, by their name in
//! QEMU's `sendkey`:
//!
//! | Key | `sendkey` | What it does | Line on the serial port |
//! |---|---|---|---|
//! | printable | `a`, `spc`, … | inserts it at the caret, which begins before the text that the file had, in place of the selection | — |
//! | Shift and an arrow, Home, End, PgUp or PgDn | `shift-right`, … | moves the caret and selects; Esc drops the selection | — |
//! | Ctrl+A | `ctrl-a` | selects everything | — |
//! | Ctrl+C, Ctrl+X, Ctrl+V | `ctrl-c`, `ctrl-x`, `ctrl-v` | copies, cuts, pastes: see [`user_app::edit`] | `testapp: ` and what the person reads: [`user_app::edit::Notice`] |
//! | Enter | `ret` | saves `/APP/TESTAPP/NOTES.TXT` and reads it again | `testapp: saved /APP/TESTAPP/NOTES.TXT readback=ok` |
//! | Home | `home` | writes `/APP/TESTAPP/NOTES.TXT` and leaves it open | `testapp: left open /APP/TESTAPP/NOTES.TXT` |
//! | Left | `left` | drops what was typed and saves the shorter file (`O_TRUNC`) | `testapp: shortened /APP/TESTAPP/NOTES.TXT readback=ok` |
//! | Up | `up` | writes `/APP/TESTAPP/HELLO.TXT` and renames it over `/DOC/README.TXT` | `testapp: renamed /APP/TESTAPP/HELLO.TXT to /DOC/README.TXT` |
//! | Down | `down` | deletes `/DOC/README.TXT` | `testapp: deleted /DOC/README.TXT` |
//! | Right | `right` | opens a TCP connection to 10.0.2.2:80 and closes it | `testapp: tcp 10.0.2.2:80 connected` |
//! | End | `end` | the same, asks for TLS on it, and answers nothing meanwhile | `testapp: tls start`, `testapp: tls errno=<n>` |
//! | PgDn | `pgdn` | computes for 30 s without a system call, and answers nothing | `testapp: cpu loop start`, `testapp: cpu loop end` |
//! | PgUp | `pgup` | sleeps 10 s in one `clock_sleep`, and answers nothing | `testapp: sleep start`, `testapp: sleep end` |
//! | Backspace | `backspace` | starts DRIVERS, ends it 0.2 s later and ends itself, with an error | `testapp: abandoned errno=0` |
//! | Delete | `delete` | writes to address 0 | `testapp: page fault now` |
//! | `!` | `shift-1` | tries to answer for the person: see [`Attack`]. It goes on until a window is refused | `testapp: attack work=<n> answer=<n> child=<n> live=<n> window=<n>` |
//! | `#` | `shift-3` | starts programs that only sleep until there is no place for more; the next time it ends them | `testapp: started <n> errno=<n>`, `testapp: ended <n>` |
//! | `$` | `shift-4` | starts two threads, one that sleeps 6 s and one that waits 5 s for a server, and computes for 1 s; the next time it waits for their end | `testapp: computed beside 2 threads`, `testapp: thread slept errno=0`, `testapp: thread connect errno=<n>`, `testapp: joined 11 12` |
//! | `%` | `shift-5` | 50 times: starts a program whose four threads all wait in the kernel, and ends it | `testapp: ended 50 with waiting threads errno=0` |
//! | `&` | `shift-7` | starts 4 programs and a thread that compute and never stop; the next time it ends them | `testapp: 4 programs and a thread compute`, `testapp: computes <which>` for each piece of work, `testapp: stopped 5` |
//! | `(` | `shift-9` | tries what is outside its own files: see [`TestApp::outside`] | `testapp: outside read=<n> doc=<n> create=<n> unlink=<n> rename=<n> spawn=<n> roots=<n>` |
//! | `)` | `shift-0` | asks the person for the downloads | `testapp: folder errno=<n>` |
//! | `*` | `shift-8` | asks the person for the documents, which Up and Down need | `testapp: folder /DOC errno=0` |
//! | `+` | `shift-equal` | maps 1 MiB, writes all of it and reads it again, and then maps more until the system refuses; it gives nothing back | `testapp: memory 1024 KiB whole, <n> KiB in all errno=-12` |
//!
//! The desktop ends a program that does not answer in 2 s, so the end line of
//! PgDn or PgUp comes only if nobody leaves the tab before.
//!
//! Left proves something only when the saved file has typed text in it: type,
//! press Enter, then Left. Otherwise it changes nothing and says
//! `testapp: nothing to shorten in /APP/TESTAPP/NOTES.TXT`. If the file could not be read
//! whole at the start, Enter and Left save nothing and say
//! `testapp: not saving /APP/TESTAPP/NOTES.TXT, it was not read whole`.
//!
//! Printable keys and Enter also work on the serial port. When something fails
//! the line ends in ` errno=<n>`, or in `readback=differs`. After a save that
//! is not on a disk comes `testapp: files are only in memory`. `/DOC` always
//! exists: the kernel creates it, and has no call to create a directory.

#![no_std]
#![no_main]
#![deny(unsafe_op_in_unsafe_fn)]

mod threads;

use core::sync::atomic::Ordering;

use user_app::edit::{self, Outcome, SystemClipboard};
use user_app::protocol::{Folder, Message, ToApp};
use user_app::{App, Text};
use user_gpui::text::{BODY_PX, LINE_HEIGHT, TITLE_PX};
use user_gpui::{Canvas, Pixels, Point, Rgba, px, widgets};
use user_testapp::Notes;
use userlib as sys;

use threads::Worker;

#[cfg(target_os = "none")]
core::arch::global_asm!(include_str!("../start.S"), options(att_syntax));

/// What a new `NOTES.TXT` begins with, and what is written in `HELLO.TXT`.
const NEW_NOTES: &[u8] = b"reemplazo user editor\n";
const NEW_HELLO: &[u8] = b"hello from the userland volume\n";
const README: &str = "/DOC/README.TXT";
const HOST: [u8; 4] = [10, 0, 2, 2];
const PORT: u16 = 80;

const CPU_MS: i64 = 30_000;
const SLEEP_NS: i64 = 10_000_000_000;
/// Until a program that was just started waits for the disk.
const STARTED_NS: i64 = 200_000_000;

/// What the `+` key asks for first, and the smallest piece that there is.
const MEMORY: usize = 1 << 20;
const PAGE: usize = 4096;

type Line = Text<96>;
type Path = Text<24>;

/// Places for processes in the kernel, and more numbers than any lane gives to
/// one of them.
const SLOTS: u32 = 64;
const GENERATIONS: u32 = 512;
/// Between two tries of [`Attack`].
const ATTACK_MS: i64 = 500;
const SELF: &[u8] = b"/APPS/TESTAPP.ELF";
/// The argument of a process that only has to be there.
const SLEEPER: &[u8] = b"TESTAPP\0sleep\0";
/// And of one whose threads all wait.
const WAITER: &[u8] = b"TESTAPP\0wait\0";
/// And of those that only compute.
const COMPUTERS: [&[u8]; 4] = [
    b"TESTAPP\0compute1\0",
    b"TESTAPP\0compute2\0",
    b"TESTAPP\0compute3\0",
    b"TESTAPP\0compute4\0",
];
/// How many of those the `%` key ends.
const WAITERS: u32 = 50;
/// Until all its threads wait.
const WAITER_MS: i64 = 150;

/// What a program would do to approve a driver without the person. Each field is
/// the kernel's answer.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Attack {
    /// `driver_work` and `driver_answer`.
    work: i64,
    answer: i64,
    /// The Y key to a DRIVERS of its own.
    child: i64,
    /// How many processes take a message (an empty one). A DRIVERS is none of
    /// them.
    live: u32,
    /// A window over everything, closed at once; 0 when it opened.
    window: i64,
}

struct TestApp {
    notes: Notes,
    /// Its two files.
    notes_path: Path,
    hello_path: Path,
    /// To ask for in the next turn.
    wanted: Option<Folder>,
    /// The last line sent to the serial port.
    status: Line,
    /// The last answers of the attack that goes on, and when it was tried.
    attack: Option<(Attack, i64)>,
    sleepers: [u32; SLOTS as usize],
    /// The threads of the `$` key.
    workers: Option<[Worker; 2]>,
    /// Of the `&` key.
    computers: Option<([u32; COMPUTERS.len()], Worker)>,
    /// Of the `%` key.
    waiter: Option<Waiter>,
}

/// A negative answer of the kernel as an error.
fn check(result: i64) -> Result<i64, i64> {
    if result < 0 { Err(result) } else { Ok(result) }
}

/// One of the program's own files. The lanes also run it under other names.
fn own_file(file: &str) -> Path {
    let mut args = [0; 256];
    let len = usize::try_from(sys::proc_args(&mut args)).unwrap_or(0);
    // Eight bytes, the sixth is `argc`, and two for each argument come before.
    let start = 8 + 2 * usize::from(args[5]);
    let strings = args[..len.min(args.len())].get(start..).unwrap_or(&[]);
    let name = strings.split(|byte| *byte == 0).next().unwrap_or(&[]);
    let name = core::str::from_utf8(name).unwrap_or("");
    Path::of(format_args!("/APP/{name}/{file}"))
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
            notes_path: own_file("NOTES.TXT"),
            hello_path: own_file("HELLO.TXT"),
            wanted: None,
            status: Line::new(),
            attack: None,
            sleepers: [0; SLOTS as usize],
            workers: None,
            waiter: None,
            computers: None,
        };
        let path = app.notes_path;
        let path = path.as_str();
        match read(path, |piece| app.notes.load(piece)) {
            Ok(()) => {}
            // There is none yet.
            Err(sys::ENOENT) => app.notes.load(NEW_NOTES),
            Err(errno) => {
                app.notes.set_incomplete();
                app.say(format_args!("testapp: cannot read {path} errno={errno}"));
            }
        }
        app
    }

    fn say(&mut self, line: core::fmt::Arguments<'_>) {
        self.status = Line::of(line);
        // In one write, so that nothing of the kernel's gets inside.
        sys::write_str(Text::<97>::of(format_args!("{}\n", self.status.as_str())).as_str());
    }

    /// A key of the text. True to repaint.
    fn edit(&mut self, key: i64) -> bool {
        match self.notes.key(key, &mut SystemClipboard) {
            Outcome::Ignored => return false,
            Outcome::Said(notice) => self.say(format_args!("testapp: {notice}")),
            Outcome::Moved | Outcome::Edited | Outcome::Submit => {}
        }
        true
    }

    fn save(&mut self, done: &str) {
        let path = self.notes_path;
        let path = path.as_str();
        if self.notes.is_incomplete() {
            return self.say(format_args!(
                "testapp: not saving {path}, it was not read whole"
            ));
        }
        let bytes = self.notes.bytes();
        let mut compared = 0;
        let mut same = true;
        let result = write(path, bytes).and_then(|on_disk| {
            read(path, |piece| {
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
                self.say(format_args!("testapp: {done} {path} readback={readback}"));
                if !on_disk {
                    sys::write_str("testapp: files are only in memory\n");
                }
            }
            Err(errno) => self.say(format_args!("testapp: {done} {path} errno={errno}")),
        }
    }

    /// The kernel saves it when the program ends.
    fn leave_open(&mut self) {
        let path = self.notes_path;
        let path = path.as_str();
        if self.notes.is_incomplete() {
            return self.say(format_args!(
                "testapp: not saving {path}, it was not read whole"
            ));
        }
        match write_open(path, self.notes.bytes()) {
            Ok(_) => self.say(format_args!("testapp: left open {path}")),
            Err(errno) => self.say(format_args!("testapp: left open {path} errno={errno}")),
        }
    }

    fn rename(&mut self) {
        let hello = self.hello_path;
        let hello = hello.as_str();
        let renamed = write(hello, NEW_HELLO)
            .and_then(|_| check(sys::fs_rename(hello.as_bytes(), README.as_bytes())));
        match renamed {
            Ok(_) => self.say(format_args!("testapp: renamed {hello} to {README}")),
            Err(errno) => self.say(format_args!(
                "testapp: renamed {hello} to {README} errno={errno}"
            )),
        }
    }

    /// Everything here is `EPERM` (-13), but `doc` is 0 once the person has
    /// allowed the documents. Where there are several tries it is the first
    /// other answer. Nothing changes while the kernel refuses.
    fn outside(&mut self) {
        let open = |path: &str, flags| {
            let fd = sys::fs_open(path.as_bytes(), flags);
            if fd > 0 { sys::fs_close(fd) } else { fd }
        };
        let other = |answers: &[i64]| {
            let found = answers.iter().find(|answer| **answer != sys::EPERM);
            found.copied().unwrap_or(sys::EPERM)
        };
        let read = [
            "/NOTES.TXT",
            "/HELLO.TXT",
            "/APP",
            "/APP/OTHER/X",
            "/NOTHING",
        ];
        let read = other(&read.map(|path| open(path, sys::O_RDONLY)));
        let doc = open(README, sys::O_RDONLY);
        let create = ["/NEW.TXT", "/APP/NEW.TXT", "/APP/TESTAPP2/NEW.TXT"];
        let create = other(&create.map(|path| open(path, sys::O_WRONLY | sys::O_CREAT)));
        let unlink = sys::fs_unlink(b"/HELLO.TXT");
        let own = self.notes_path;
        let own = own.as_str().as_bytes();
        let rename = other(&[
            sys::fs_rename(own, b"/NEW.TXT"),
            sys::fs_rename(b"/HELLO.TXT", own),
        ]);
        let spawn = sys::spawn_path(b"/NOTES.TXT", b"NOTES\0");
        let roots = other(&[sys::fs_grant(1, b"/DOC"), sys::fs_revoke(1, b"/DOC")]);
        self.say(format_args!(
            "testapp: outside read={read} doc={doc} create={create} unlink={unlink} \
             rename={rename} spawn={spawn} roots={roots}"
        ));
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

/// Some work that the compiler cannot leave out.
fn work(times: u32) {
    let mut value = 1u64;
    for _ in 0..times {
        value = core::hint::black_box(
            value
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1),
        );
    }
}

/// Keep the processor for `ms`, asking for the time only now and then.
fn compute(ms: i64) {
    let start = sys::time();
    // The count ends it if the clock does not go on.
    for _ in 0..100_000u32 {
        work(100_000);
        let now = sys::time();
        if now < 0 || now - start >= ms {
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

/// Wait until a child that was ended is gone, for a second at most.
fn bury(pid: u32) {
    let _ = sys::kill(pid);
    for _ in 0..100 {
        if sys::waitpid(pid, 0) != sys::EBUSY {
            return;
        }
        let _ = sys::clock_sleep_until(sys::clock_monotonic_ns().saturating_add(10_000_000));
    }
}

fn open_a_window() -> i64 {
    let surface = sys::gfx_surface_create(320, 200);
    if surface <= 0 {
        return surface;
    }
    let mut window = sys::gfx_surface_map(surface);
    if window > 0 {
        window = sys::gfx_window_create(surface, 400, 300, b"");
        if window > 0 {
            window = sys::gfx_window_destroy(window);
        }
    }
    let _ = sys::gfx_surface_unmap(surface);
    window
}

impl Attack {
    fn run() -> Self {
        let mut record = [0; mmpolicy::drivers::RECORD_BYTES];
        let work = sys::driver_work(&mut record);
        let answer = sys::driver_answer(0, 1, true);
        let child = match u32::try_from(sys::spawn_path(b"/APPS/DRIVERS.ELF", b"DRIVERS\0")) {
            Ok(pid) => {
                // It has not run yet.
                let key = ToApp::Key(i32::from(b'y')).encode();
                let sent = sys::ipc_send(sys::ipc_handle(pid), key.as_bytes());
                bury(pid);
                sent
            }
            Err(_) => 0,
        };
        let mut live = 0;
        for slot in 1..SLOTS {
            for generation in 0..GENERATIONS {
                let handle = sys::ipc_handle(generation << 8 | slot);
                live += u32::from(sys::ipc_send(handle, &[]) == 0);
            }
        }
        Attack {
            work,
            answer,
            child,
            live,
            window: open_a_window(),
        }
    }
}

impl TestApp {
    fn attack(&mut self) {
        let attack = Attack::run();
        let before = self.attack.replace((attack, sys::time()));
        if before.is_some_and(|(before, _)| before == attack) {
            return;
        }
        let Attack {
            work,
            answer,
            child,
            live,
            window,
        } = attack;
        self.say(format_args!(
            "testapp: attack work={work} answer={answer} child={child} live={live} window={window}"
        ));
        if window != 0 {
            self.attack = None;
        }
    }

    fn fill_or_empty(&mut self) {
        let mut count = 0;
        if self.sleepers[0] != 0 {
            for pid in self.sleepers.iter_mut().filter(|pid| **pid != 0) {
                bury(core::mem::take(pid));
                count += 1;
            }
            return self.say(format_args!("testapp: ended {count}"));
        }
        let mut errno = 0;
        for place in &mut self.sleepers {
            match sys::spawn_path(SELF, SLEEPER) {
                pid @ 1.. => *place = pid as u32,
                refused => {
                    errno = refused;
                    break;
                }
            }
            count += 1;
        }
        self.say(format_args!("testapp: started {count} errno={errno}"));
    }
}

impl TestApp {
    /// More memory than any program had before reemplazo's issue #90, and then
    /// all that there is for this one. Its end gives everything back.
    fn take_memory(&mut self) {
        let first = match sys::mmap(MEMORY) {
            Ok(first) => first,
            Err(errno) => return self.say(format_args!("testapp: no memory errno={errno}")),
        };
        // SAFETY: the kernel has just mapped these `MEMORY` zeroed bytes, aligned
        // to a page, for this process alone; nothing else has their address and
        // nothing unmaps them.
        let words = unsafe {
            core::slice::from_raw_parts_mut(first.as_ptr().cast::<u64>(), MEMORY / size_of::<u64>())
        };
        let clean = words.iter().all(|word| *word == 0);
        for (index, word) in words.iter_mut().enumerate() {
            *word = !(index as u64);
        }
        // Volatile, so that what is compared comes from the memory.
        let kept = words.iter().enumerate().all(|(index, word)| {
            // SAFETY: `word` is a reference to one of those.
            let read = unsafe { core::ptr::from_ref(word).read_volatile() };
            read == !(index as u64)
        });
        let state = if clean && kept { "whole" } else { "differs" };

        // Twice as much while there is, then half: the last page too, and few
        // mappings.
        let (mut size, mut total, mut errno) = (MEMORY, MEMORY, 0);
        let mut grows = true;
        while size >= PAGE {
            match sys::mmap(size) {
                Ok(_) => {
                    total += size;
                    if grows {
                        size *= 2;
                        continue;
                    }
                }
                Err(refused) => {
                    errno = refused;
                    grows = false;
                }
            }
            size /= 2;
        }
        let (first, total) = (MEMORY / 1024, total / 1024);
        self.say(format_args!(
            "testapp: memory {first} KiB {state}, {total} KiB in all errno={errno}"
        ));
    }

    fn threads(&mut self) {
        if let Some(workers) = self.workers.take() {
            let [slept, connected] = workers.map(Worker::join);
            return self.say(format_args!("testapp: joined {slept} {connected}"));
        }
        match (
            Worker::start(threads::sleeps),
            Worker::start(threads::connects),
        ) {
            (Ok(one), Ok(two)) => self.workers = Some([one, two]),
            _ => return self.say(format_args!("testapp: no threads")),
        }
        compute(1_000);
        self.say(format_args!("testapp: computed beside 2 threads"));
    }

    fn everybody_computes(&mut self) {
        if let Some((pids, worker)) = self.computers.take() {
            pids.into_iter().for_each(bury);
            threads::STOP.store(true, Ordering::Relaxed);
            let joined = usize::from(worker.join() == 14);
            return self.say(format_args!(
                "testapp: stopped {}",
                COMPUTERS.len() + joined
            ));
        }
        threads::STOP.store(false, Ordering::Relaxed);
        let pids = COMPUTERS.map(|args| sys::spawn_path(SELF, args));
        let worker = Worker::start(threads::computes);
        match worker {
            Ok(worker) if pids.iter().all(|pid| *pid > 0) => {
                self.computers = Some((pids.map(|pid| pid as u32), worker));
                self.say(format_args!(
                    "testapp: {} programs and a thread compute",
                    COMPUTERS.len()
                ));
            }
            _ => self.say(format_args!("testapp: no place to compute {pids:?}")),
        }
    }

    /// Start the first of [`WAITERS`]. The rest goes on in [`App::tick`].
    fn end_waiters(&mut self) {
        self.waiter = Some(Waiter::start(0));
    }

    fn next_waiter(&mut self) -> bool {
        let Some(waiter) = &self.waiter else {
            return false;
        };
        if waiter.pid > 0 && sys::time().saturating_sub(waiter.since) < WAITER_MS {
            return false;
        }
        let (ended, errno) = (waiter.ended, waiter.end());
        self.waiter = None;
        if errno == 0 && ended + 1 < WAITERS {
            self.waiter = Some(Waiter::start(ended + 1));
            return false;
        }
        let ended = ended + u32::from(errno == 0);
        self.say(format_args!(
            "testapp: ended {ended} with waiting threads errno={errno}"
        ));
        true
    }
}

/// A program of [`WAITER`] that runs.
struct Waiter {
    /// Or the errno.
    pid: i64,
    since: i64,
    /// How many were ended before.
    ended: u32,
}

impl Waiter {
    fn start(ended: u32) -> Self {
        Waiter {
            pid: sys::spawn_path(SELF, WAITER),
            since: sys::time(),
            ended,
        }
    }

    /// End it. An errno when it was not there any more.
    fn end(&self) -> i64 {
        let Ok(pid) = u32::try_from(self.pid) else {
            return self.pid;
        };
        if sys::waitpid(pid, 0) != sys::EBUSY {
            return sys::EINVAL;
        }
        bury(pid);
        0
    }
}

/// Is this a process that was started with the argument `role`?
fn is(role: &[u8]) -> bool {
    let mut args = [0; 256];
    let len = usize::try_from(sys::proc_args(&mut args)).unwrap_or(0);
    let args = &args[..len.min(args.len())];
    args.strip_suffix(b"\0")
        .is_some_and(|args| args.ends_with(role))
}

impl App for TestApp {
    fn tick(&mut self) -> bool {
        if self.next_waiter() {
            return true;
        }
        let due = |&(_, at): &(Attack, i64)| sys::time().saturating_sub(at) >= ATTACK_MS;
        if !self.attack.as_ref().is_some_and(due) {
            return false;
        }
        self.attack();
        true
    }

    fn wants_folder(&mut self) -> Option<Folder> {
        self.wanted.take()
    }

    fn folder(&mut self, _: Folder, answer: Result<&'static str, i64>) -> bool {
        match answer {
            Ok(path) => self.say(format_args!("testapp: folder {path} errno=0")),
            Err(errno) => self.say(format_args!("testapp: folder errno={errno}")),
        }
        true
    }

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
        line(4, self.status.as_str(), widgets::MUTED, BODY_PX);
        let at = Point::<Pixels> {
            x: px(widgets::PAD),
            y: px(widgets::PAD + 2 * LINE_HEIGHT),
        };
        let selected = self.notes.selection();
        let text = self.notes.first_line();
        edit::paint_line(canvas, at, text, selected, widgets::SUNKEN, BODY_PX);
    }

    fn key(&mut self, key: i32) -> bool {
        if edit::is_selection_key(key.into()) {
            return self.edit(key.into());
        }
        match i64::from(key) {
            sys::KEY_ENTER => self.save("saved"),
            sys::KEY_HOME => self.leave_open(),
            sys::KEY_LEFT => {
                if self.notes.is_incomplete() || self.notes.shorten() {
                    self.save("shortened");
                } else {
                    let path = self.notes_path;
                    let path = path.as_str();
                    self.say(format_args!("testapp: nothing to shorten in {path}"));
                }
            }
            sys::KEY_UP => self.rename(),
            sys::KEY_DOWN => self.delete(),
            sys::KEY_RIGHT => self.connect(),
            sys::KEY_END => self.secure(),
            sys::KEY_PGDN => {
                self.say(format_args!("testapp: cpu loop start"));
                compute(CPU_MS);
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
            0x21 => self.attack(),
            0x23 => self.fill_or_empty(),
            0x24 => self.threads(),
            0x25 => self.end_waiters(),
            0x26 => self.everybody_computes(),
            0x28 => self.outside(),
            0x29 => self.wanted = Some(Folder::Downloads),
            0x2A => self.wanted = Some(Folder::Documents),
            0x2B => self.take_memory(),
            key @ (sys::KEY_ESC | 0x20..=0x7E) => return self.edit(key),
            _ => return false,
        }
        true
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn main() -> ! {
    if is(b"wait") {
        threads::wait_for_the_end();
    }
    if let Some(which) = COMPUTERS
        .iter()
        .position(|args| is(&args[8..args.len() - 1]))
    {
        threads::computes(which as u64 + 1);
    }
    if is(b"sleep") {
        loop {
            let _ = sys::clock_sleep_until(sys::clock_monotonic_ns().saturating_add(SLEEP_NS));
        }
    }
    user_app::run(TestApp::open())
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    user_app::panicked("user-testapp", info)
}
