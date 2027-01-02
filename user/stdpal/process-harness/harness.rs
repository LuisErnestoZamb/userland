//! Host proof for the exact generated process backend (patches `0018`, `0021`
//! and `0022`) and the pipe backend under it, over a fake kernel that models `spawn_stdio`,
//! `waitpid` and `kill` as `kernel/src/userland/spawn.rs` has them, and the pipes
//! of `kernel/src/userland/pipe.rs`.
//!
//! There is one thread. The children do their work while the backend sleeps or
//! lets the others run, and the clock only moves in a sleep, so a test that waits
//! for a minute takes no time and always goes the same way.

#![feature(
    core_io_borrowed_buf,
    exact_size_is_empty,
    io_error_input_output_error,
    io_error_uncategorized
)]
#![allow(dead_code)]

use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsStr;
use std::io::ErrorKind;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

pub use std::{ffi, fmt, num, path, slice, sync};

/// std's `io`, plus the crate-internal `const_error!` the backends use.
pub mod io {
    pub use std::io::{
        BorrowedCursor, Error, ErrorKind, IoSlice, IoSliceMut, Result, Stderr, Stdout,
    };

    macro_rules! const_error {
        ($kind:expr, $message:expr $(,)?) => {
            std::io::Error::new($kind, $message)
        };
    }
    pub(crate) use const_error;
}

pub mod process {
    use crate::sys::pipe::Pipe;

    pub struct StdioPipes {
        pub stdin: Option<Pipe>,
        pub stdout: Option<Pipe>,
        pub stderr: Option<Pipe>,
    }
}

/// The clock of the fake kernel.
pub mod time {
    pub use std::time::Duration;

    pub struct Instant(Duration);

    impl Instant {
        pub fn now() -> Self {
            Self(crate::kernel(|k| k.clock))
        }

        pub fn elapsed(&self) -> Duration {
            crate::kernel(|k| k.clock) - self.0
        }
    }
}

/// Nothing waits here: the children run instead.
pub mod thread {
    pub fn yield_now() {
        crate::kernel(crate::Kernel::run_children);
    }

    pub fn sleep(pause: std::time::Duration) {
        crate::kernel(|k| {
            k.sleeps.push(pause);
            k.clock += pause.max(k.sleep_at_least);
            for child in k.children.values_mut() {
                child.left = child.left.saturating_sub(1);
            }
            k.run_children();
        });
    }
}

mod sys;
use sys::error::decode_error_kind;
use sys::pipe::Pipe;
use sys::process::reemplazo::{Command, ExitStatus, Process, Stdio, output, read_output};

const EINVAL: i64 = -1;
const E2BIG: i64 = -7;
const EAGAIN: i64 = -11;
const ENOMEM: i64 = -12;
const EPERM: i64 = -13;
const EBUSY: i64 = -16;

const PIPE_FD_TAG: u64 = 0x8000_0000;
const FILE_FD_TAG: u64 = 0x4000_0000;
/// What a pipe of the kernel holds: from the least to the most, by the memory that
/// is free when it is made.
const MIN_CAPACITY: usize = 4096;
const MAX_CAPACITY: usize = 65_536;
/// The bytes of arguments that the kernel takes for a child with the smallest
/// stack: a quarter of it.
const ARGV_STRINGS_CAP: usize = 16 * 1024;

/// What a child does before it ends, in order.
enum Step {
    /// All of the bytes to its descriptor 1 or 2.
    Write(usize, Vec<u8>),
    /// Its input to its output, until the input ends.
    Copy,
    /// Nothing until the clock says so.
    Until(Duration),
}

#[derive(Default)]
struct Child {
    /// How many sleeps it still runs.
    left: u32,
    code: i64,
    steps: VecDeque<Step>,
    /// The map that it was started with.
    map: [u64; 3],
}

#[derive(Default)]
struct Ring {
    bytes: VecDeque<u8>,
    capacity: usize,
    /// Whether the parent has the reading and the writing end.
    ours: [bool; 2],
    /// How many children have each.
    theirs: [usize; 2],
}

impl Ring {
    fn open(&self, end: usize) -> bool {
        self.ours[end] || self.theirs[end] > 0
    }
}

/// An open file, which the parent and its children share.
#[derive(Default)]
struct OpenFile {
    bytes: Vec<u8>,
    position: usize,
    /// Whether it is open for reading and for writing.
    access: [bool; 2],
    /// How many descriptors name it.
    descriptors: usize,
}

/// The number of the open file that a descriptor names.
fn file(fd: u64) -> Option<usize> {
    (fd >> 28 == FILE_FD_TAG >> 28).then(|| (fd - FILE_FD_TAG) as usize)
}

/// The ring and the end that a descriptor names.
fn place(fd: u64) -> Option<(usize, usize)> {
    let body = usize::try_from(fd.checked_sub(PIPE_FD_TAG)?).ok()?;
    Some((body >> 1, body & 1))
}

#[derive(Default)]
struct Kernel {
    /// The variables and the current directory of the parent, which the kernel does
    /// not know; `None` is `/`.
    variables: Vec<(&'static str, &'static str)>,
    current: Option<std::path::PathBuf>,
    children: BTreeMap<u32, Child>,
    /// What the next spawn gives; `EINVAL` without one.
    next: Option<Result<Child, i64>>,
    spawned: Vec<(Vec<u8>, Vec<u8>)>,
    maps: Vec<[u64; 3]>,
    /// By number. The place of a closed one is used again.
    rings: Vec<Ring>,
    files: Vec<OpenFile>,
    /// How many pipes there is memory for; `None` for as many as asked.
    room: Option<usize>,
    /// The new pipes are of the largest capacity, and not of the least.
    large: bool,
    waits: usize,
    kills: usize,
    /// `kill` answers this and does nothing.
    kill_refusal: Option<i64>,
    sleeps: Vec<Duration>,
    clock: Duration,
    /// The clock moves at least this much in a sleep.
    sleep_at_least: Duration,
}

impl Kernel {
    /// Let each child go as far as its pipes allow. One that has nothing left to
    /// do ends, and its ends close.
    fn run_children(&mut self) {
        let Kernel {
            children,
            rings,
            files,
            clock,
            ..
        } = self;
        for child in children.values_mut() {
            while let Some(step) = child.steps.front_mut() {
                let done = match step {
                    Step::Write(stream, bytes) => {
                        // The console and the null device take all of it.
                        if let Some((ring, _)) = place(child.map[*stream]) {
                            let ring = &mut rings[ring];
                            assert!(ring.open(0), "the child has no reader");
                            let room = ring.capacity - ring.bytes.len();
                            ring.bytes.extend(bytes.drain(..room.min(bytes.len())));
                            bytes.is_empty()
                        } else if let Some(number) = file(child.map[*stream]) {
                            let file = &mut files[number];
                            file.bytes.truncate(file.position);
                            file.bytes.append(bytes);
                            file.position = file.bytes.len();
                            true
                        } else {
                            true
                        }
                    }
                    Step::Copy => {
                        let (from, _) = place(child.map[0]).expect("no input");
                        let (to, _) = place(child.map[1]).expect("no output");
                        let room = rings[to].capacity - rings[to].bytes.len();
                        let count = room.min(rings[from].bytes.len());
                        let bytes: Vec<u8> = rings[from].bytes.drain(..count).collect();
                        rings[to].bytes.extend(bytes);
                        rings[from].bytes.is_empty() && !rings[from].open(1)
                    }
                    Step::Until(time) => *clock >= *time,
                };
                if !done {
                    break;
                }
                child.steps.pop_front();
            }
            if child.left == 0 && child.steps.is_empty() {
                for fd in std::mem::take(&mut child.map) {
                    if let Some((ring, end)) = place(fd) {
                        rings[ring].theirs[end] -= 1;
                    }
                    if let Some(number) = file(fd) {
                        files[number].descriptors -= 1;
                    }
                }
            }
        }
    }

    /// The parent opens a file with `bytes` in it, at their end.
    fn open_file(&mut self, bytes: &[u8], access: [bool; 2]) -> sys::fs::File {
        self.files.push(OpenFile {
            bytes: bytes.into(),
            position: bytes.len(),
            access,
            descriptors: 1,
        });
        sys::fs::File(FILE_FD_TAG | (self.files.len() - 1) as u64)
    }

    fn close_file(&mut self, fd: u64) {
        self.files[file(fd).expect("no file")].descriptors -= 1;
    }

    fn open_ends(&self) -> usize {
        let ours = self.rings.iter().flat_map(|ring| ring.ours);
        ours.filter(|&open| open).count()
    }

    fn pipe_call(&mut self, nr: u64, a1: u64, a2: u64, a3: u64) -> i64 {
        if nr == 60 {
            assert_eq!(a2, 16);
            let is_free = |ring: &Ring| !ring.open(0) && !ring.open(1);
            let used = self.rings.iter().filter(|ring| !is_free(ring)).count();
            if self.room.is_some_and(|room| used >= room) {
                return ENOMEM;
            }
            let index = self.rings.iter().position(is_free).unwrap_or(used);
            if index == self.rings.len() {
                self.rings.push(Ring::default());
            }
            self.rings[index] = Ring {
                ours: [true; 2],
                capacity: if self.large {
                    MAX_CAPACITY
                } else {
                    MIN_CAPACITY
                },
                ..Ring::default()
            };
            let fd = PIPE_FD_TAG | (index as u64) << 1;
            // SAFETY: the backend's live buffer of the 16 bytes that it passed.
            unsafe { (a1 as *mut [u64; 2]).write_unaligned([fd, fd | 1]) };
            return 0;
        }
        let (index, end) = place(a1).expect("no pipe");
        let ring = &mut self.rings[index];
        assert!(ring.ours[end], "system call {nr} on an end that is closed");
        match (nr, end) {
            (11, _) => {
                ring.ours[end] = false;
                0
            }
            (12, 0) if ring.bytes.is_empty() => {
                if ring.open(1) {
                    EAGAIN
                } else {
                    0
                }
            }
            (12, 0) => {
                let count = ring.bytes.len().min(a3 as usize);
                // SAFETY: the backend's live buffer of `a3` bytes.
                let out = unsafe { std::slice::from_raw_parts_mut(a2 as *mut u8, count) };
                out.iter_mut()
                    .for_each(|byte| *byte = ring.bytes.pop_front().unwrap());
                count as i64
            }
            (13, 1) if !ring.open(0) => EPERM,
            (13, 1) if ring.bytes.len() == ring.capacity => EAGAIN,
            (13, 1) => {
                let count = (ring.capacity - ring.bytes.len()).min(a3 as usize);
                // SAFETY: as above.
                ring.bytes
                    .extend(unsafe { std::slice::from_raw_parts(a2 as *const u8, count) });
                count as i64
            }
            _ => EPERM,
        }
    }

    /// Give the child the ends in `map`, which the parent must have, or refuse.
    fn give(&mut self, map: [u64; 3]) -> Result<(), i64> {
        for (stream, value) in map.into_iter().enumerate() {
            if value <= 1 {
                continue;
            }
            if let Some(number) = file(value) {
                let file = self.files.get(number).filter(|file| file.descriptors > 0);
                if !file.ok_or(EINVAL)?.access[usize::from(stream != 0)] {
                    return Err(EPERM);
                }
                continue;
            }
            let (index, end) = place(value).ok_or(EINVAL)?;
            if !self.rings.get(index).is_some_and(|ring| ring.ours[end]) {
                return Err(EINVAL);
            }
            if end != usize::from(stream != 0) {
                return Err(EPERM);
            }
        }
        for (index, end) in map.into_iter().filter_map(place) {
            self.rings[index].theirs[end] += 1;
        }
        for number in map.into_iter().filter_map(file) {
            self.files[number].descriptors += 1;
        }
        Ok(())
    }
}

static KERNEL: Mutex<Option<Kernel>> = Mutex::new(None);
static SERIAL: Mutex<()> = Mutex::new(());

fn kernel<T>(f: impl FnOnce(&mut Kernel) -> T) -> T {
    let mut kernel = KERNEL.lock().unwrap_or_else(|poison| poison.into_inner());
    f(kernel.get_or_insert_with(Kernel::default))
}

fn fresh() -> MutexGuard<'static, ()> {
    let guard = SERIAL.lock().unwrap_or_else(|poison| poison.into_inner());
    kernel(|k| *k = Kernel::default());
    guard
}

const PID: u32 = 0x0003_0007;

/// `spawn_stdio`, the only call with more than four arguments.
#[unsafe(no_mangle)]
extern "C" fn reemplazo_harness_syscall6(
    nr: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    a4: u64,
    a5: u64,
    a6: u64,
) -> i64 {
    assert_eq!((nr, a6), (94, 24));
    // SAFETY: the pointers come from live buffers of the backend under test, with
    // the lengths it passed.
    let bytes = |at: u64, len: u64| unsafe {
        std::slice::from_raw_parts(at as *const u8, len as usize).to_vec()
    };
    let map = bytes(a5, a6);
    let value = |place: usize| map[place * 8..][..8].try_into().unwrap();
    let map = [0, 1, 2].map(|place| u64::from_le_bytes(value(place)));
    kernel(|k| {
        k.spawned.push((bytes(a1, a2), bytes(a3, a4)));
        k.maps.push(map);
        if a4 > ARGV_STRINGS_CAP as u64 {
            return E2BIG;
        }
        let child = match k.next.take().unwrap_or(Err(EINVAL)) {
            Ok(child) => child,
            Err(errno) => return errno,
        };
        if let Err(errno) = k.give(map) {
            return errno;
        }
        k.children.insert(PID, Child { map, ..child });
        i64::from(PID)
    })
}

#[unsafe(no_mangle)]
extern "C" fn reemplazo_harness_syscall(nr: u64, a1: u64, a2: u64, a3: u64, _a4: u64) -> i64 {
    kernel(|k| match nr {
        11..=13 | 60 => k.pipe_call(nr, a1, a2, a3),
        23 => {
            k.waits += 1;
            assert_eq!(a2, 0, "WNOHANG makes a child that runs look like success");
            let pid = a1 as u32;
            match k.children.get(&pid) {
                None => EINVAL,
                Some(child) if child.left > 0 || !child.steps.is_empty() => EBUSY,
                Some(_) => {
                    // The ends of one that did nothing at all close here.
                    k.run_children();
                    k.children.remove(&pid).unwrap().code
                }
            }
        }
        24 => {
            k.kills += 1;
            if let Some(errno) = k.kill_refusal {
                return errno;
            }
            match k.children.get_mut(&(a1 as u32)) {
                // A live child (`spawn.rs`'s `terminate`) ends a little later, with
                // the status 0, whatever it was waiting for.
                Some(child) if child.left > 0 || !child.steps.is_empty() => {
                    child.steps.clear();
                    (child.left, child.code) = (1, 0);
                    0
                }
                _ => EPERM,
            }
        }
        _ => panic!("system call {nr}"),
    })
}

fn command(args: &[&str]) -> Command {
    let mut command = Command::new(OsStr::new("/APPS/CHILD.ELF"));
    for arg in args {
        command.arg(OsStr::new(arg));
    }
    command
}

/// What the next child does.
fn prepare(left: u32, code: i64, steps: impl Into<VecDeque<Step>>) {
    let child = Child {
        left,
        code,
        steps: steps.into(),
        map: [0; 3],
    };
    kernel(|k| k.next = Some(Ok(child)));
}

/// Start a child that runs for `left` sleeps and ends with `code`.
fn child(left: u32, code: i64) -> Process {
    prepare(left, code, []);
    let (process, pipes) = command(&[]).spawn(Stdio::Inherit, true).unwrap();
    assert!(pipes.stdin.is_none() && pipes.stdout.is_none() && pipes.stderr.is_none());
    assert_eq!(process.id(), PID);
    process
}

/// The kind of the error of a spawn that must not reach the kernel.
fn refused(mut command: Command, default: Stdio) -> ErrorKind {
    let error = command.spawn(default, true).err().expect("it was started");
    assert!(kernel(|k| k.spawned.is_empty()), "the kernel was asked");
    assert_eq!(kernel(|k| k.open_ends()), 0, "a pipe is left");
    error.kind()
}

#[test]
fn spawn_passes_the_path_and_the_arguments() {
    let _guard = fresh();
    kernel(|k| k.next = Some(Ok(Child::default())));
    command(&["one", "", "a b"])
        .spawn(Stdio::Inherit, true)
        .unwrap();
    let (path, argv) = kernel(|k| k.spawned.remove(0));
    assert_eq!(path, b"/APPS/CHILD.ELF");
    assert_eq!(argv, b"/APPS/CHILD.ELF\0one\0\0a b\0");
}

#[test]
fn many_and_large_arguments_arrive_whole() {
    let _guard = fresh();
    let mut arguments: Vec<String> = (0..1000).map(|n| format!("argument {n}")).collect();
    arguments[500] = "x".repeat(2000);
    arguments.push(String::new());
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    kernel(|k| k.next = Some(Ok(Child::default())));
    command(&arguments).spawn(Stdio::Inherit, true).unwrap();
    let (_, argv) = kernel(|k| k.spawned.remove(0));
    let argv = argv.strip_suffix(b"\0").unwrap();
    let got: Vec<&[u8]> = argv.split(|&byte| byte == 0).collect();
    assert_eq!(got.len(), 1002);
    assert_eq!(got[0], b"/APPS/CHILD.ELF");
    let sent = arguments.iter().map(|argument| argument.as_bytes());
    assert!(got[1..].iter().copied().eq(sent));
}

#[test]
fn arguments_that_do_not_fit_in_the_child_are_an_error() {
    let _guard = fresh();
    // The name of the program takes 16 with its NUL, and the argument has one too.
    let most = ARGV_STRINGS_CAP - 17;
    kernel(|k| k.next = Some(Ok(Child::default())));
    command(&[&"x".repeat(most)])
        .spawn(Stdio::Inherit, true)
        .unwrap();
    assert_eq!(kernel(|k| k.spawned[0].1.len()), ARGV_STRINGS_CAP);

    let many = vec![""; ARGV_STRINGS_CAP - 15];
    for arguments in [&["x".repeat(most + 1).as_str()][..], &many] {
        kernel(|k| k.next = Some(Ok(Child::default())));
        // The pipes that were made for it are closed too.
        let error = command(arguments).spawn(Stdio::MakePipe, true).err();
        let raw = error.expect("it was started").raw_os_error().unwrap();
        assert_eq!(i64::from(raw), E2BIG);
        assert_eq!(decode_error_kind(raw), ErrorKind::ArgumentListTooLong);
        let (_, argv) = kernel(|k| k.spawned.pop().unwrap());
        assert_eq!(argv.len(), ARGV_STRINGS_CAP + 1, "the kernel saw all of it");
        assert_eq!(kernel(|k| k.open_ends()), 0);
    }
}

#[test]
fn a_nul_in_an_argument_is_refused() {
    let _guard = fresh();
    assert_eq!(
        refused(command(&["a\0b"]), Stdio::Inherit),
        ErrorKind::InvalidInput
    );
}

#[test]
fn a_child_that_begins_empty_and_in_the_root_is_started() {
    let _guard = fresh();
    let started = |change: fn(&mut Command)| {
        prepare(0, 0, []);
        let mut command = command(&[]);
        change(&mut command);
        command.spawn(Stdio::Inherit, true).unwrap();
        kernel(|k| k.spawned.pop().unwrap().0)
    };
    started(|command| command.env_mut().clear());
    started(|command| command.env_mut().remove(OsStr::new("KEY")));
    started(|command| command.cwd(OsStr::new("/")));
    kernel(|k| {
        k.variables = vec![("KEY", "value")];
        k.current = Some("/dir".into());
    });
    started(|command| {
        command.env_mut().clear();
        command.cwd(OsStr::new("/"));
    });
    started(|command| {
        command.env_mut().remove(OsStr::new("KEY"));
        command.cwd(OsStr::new("/dir/.."));
    });
}

#[test]
fn a_program_is_a_path_only_with_a_slash() {
    let _guard = fresh();
    for (program, expected) in [("hello", "hello"), ("dir/hello", "/dir/hello")] {
        prepare(0, 0, []);
        let mut command = Command::new(OsStr::new(program));
        command.spawn(Stdio::Inherit, true).unwrap();
        let (path, argv) = kernel(|k| k.spawned.pop().unwrap());
        assert_eq!(path, expected.as_bytes());
        assert_eq!(argv, format!("{program}\0").as_bytes());
    }
}

#[test]
fn environment_and_directory_are_unsupported() {
    let _guard = fresh();
    let mut with_variable = command(&[]);
    with_variable
        .env_mut()
        .set(OsStr::new("KEY"), OsStr::new("value"));
    assert_eq!(
        refused(with_variable, Stdio::Inherit),
        ErrorKind::Unsupported
    );
    let mut elsewhere = command(&[]);
    elsewhere.cwd(OsStr::new("/dir"));
    assert_eq!(refused(elsewhere, Stdio::Inherit), ErrorKind::Unsupported);
    let mut nowhere = command(&[]);
    nowhere.cwd(OsStr::new("/none"));
    assert_eq!(refused(nowhere, Stdio::Inherit), ErrorKind::NotFound);
    // What the child would inherit and cannot get.
    kernel(|k| k.variables = vec![("KEY", "value")]);
    assert_eq!(
        refused(command(&[]), Stdio::Inherit),
        ErrorKind::Unsupported
    );
    kernel(|k| {
        k.variables.clear();
        k.current = Some("/dir".into());
    });
    assert_eq!(
        refused(command(&[]), Stdio::Inherit),
        ErrorKind::Unsupported
    );
}

#[test]
fn other_streams_are_unsupported() {
    let _guard = fresh();
    let set: [fn(&mut Command, Stdio); 3] = [Command::stdin, Command::stdout, Command::stderr];
    for (place, last) in set.into_iter().enumerate() {
        for stream in [Stdio::ParentStdout, Stdio::ParentStderr] {
            // Its own output and error go to the same place of the child.
            if matches!(
                (place, &stream),
                (1, Stdio::ParentStdout) | (2, Stdio::ParentStderr)
            ) {
                continue;
            }
            let mut command = command(&[]);
            // The pipes that were made for the streams before it are closed.
            for before in &set[..place] {
                before(&mut command, Stdio::MakePipe);
            }
            last(&mut command, stream);
            let error = command.spawn(Stdio::Inherit, true).err().unwrap();
            assert_eq!(error.kind(), ErrorKind::Unsupported);
        }
    }
    assert!(kernel(|k| k.spawned.is_empty()), "the kernel was asked");
    assert_eq!(kernel(|k| k.open_ends()), 0);
}

#[test]
fn an_existing_pipe_is_the_childs_end_in_its_place() {
    let _guard = fresh();
    prepare(0, 0, []);
    let (reader, _writer) = sys::pipe::pipe().unwrap();
    let value = reader.fd();
    let mut command = command(&[]);
    command.stdin(Stdio::InheritPipe(reader));
    let (_process, _pipes) = command.spawn(Stdio::Inherit, true).unwrap();
    thread::yield_now();
    assert_eq!(kernel(|k| *k.maps.last().unwrap()), [value, 0, 0]);
}

#[test]
fn a_file_is_shared_with_the_children_and_keeps_its_position() {
    let _guard = fresh();
    let shared = kernel(|k| k.open_file(b"parent ", [false, true]));
    let value = shared.fd();
    assert_eq!(value, FILE_FD_TAG);
    let mut command = command(&[]);
    command.stdout(Stdio::InheritFile(shared));
    for text in ["one ", "two"] {
        prepare(0, 0, [Step::Write(1, text.into())]);
        let (mut process, pipes) = command.spawn(Stdio::Inherit, true).unwrap();
        assert!(pipes.stdout.is_none());
        assert_eq!(kernel(|k| *k.maps.last().unwrap()), [0, value, 0]);
        // The child's own, and that of this process, which spawn did not close.
        assert_eq!(kernel(|k| k.files[0].descriptors), 2);
        thread::yield_now();
        assert_eq!(process.wait().unwrap(), ExitStatus::Exited(0));
        assert_eq!(kernel(|k| k.files[0].descriptors), 1);
    }
    // The second one went on where the first one stopped.
    assert_eq!(kernel(|k| k.files[0].bytes.clone()), b"parent one two");
    assert_eq!(kernel(|k| k.files[0].position), 14);
    drop(command);
    assert_eq!(kernel(|k| k.files[0].descriptors), 0);
}

#[test]
fn a_file_that_is_not_open_for_the_stream_is_refused() {
    let _guard = fresh();
    let set: [fn(&mut Command, Stdio); 3] = [Command::stdin, Command::stdout, Command::stderr];
    for (place, set) in set.into_iter().enumerate() {
        // Open only for what this stream does not do.
        let wrong = kernel(|k| k.open_file(b"", [place != 0, place == 0]));
        prepare(0, 0, []);
        let mut command = command(&[]);
        set(&mut command, Stdio::InheritFile(wrong));
        let error = command.spawn(Stdio::MakePipe, true).err().unwrap();
        let raw = error.raw_os_error().unwrap();
        assert_eq!(decode_error_kind(raw), ErrorKind::PermissionDenied);
        assert_eq!(kernel(|k| (k.open_ends(), k.children.len())), (0, 0));
        assert_eq!(kernel(|k| k.files[place].descriptors), 1);
    }
}

#[test]
fn a_program_gives_its_own_output_to_the_child_in_the_same_place() {
    let _guard = fresh();
    prepare(0, 0, []);
    let mut command = command(&[]);
    command.stdout(Stdio::ParentStdout);
    command.stderr(Stdio::ParentStderr);
    let (_process, _pipes) = command.spawn(Stdio::Inherit, true).unwrap();
    thread::yield_now();
    assert_eq!(kernel(|k| *k.maps.last().unwrap()), [0, 0, 0]);
}

#[test]
fn each_stream_has_its_place_in_the_map() {
    let _guard = fresh();
    let start = |mut command: Command, default| {
        prepare(0, 0, []);
        let (_process, pipes) = command.spawn(default, true).unwrap();
        // It ends, so its ends close.
        thread::yield_now();
        (pipes, kernel(|k| *k.maps.last().unwrap()))
    };
    assert_eq!(start(command(&[]), Stdio::Inherit).1, [0, 0, 0]);

    // What the program asked for goes before the default.
    let mut mixed = command(&[]);
    mixed.stdin(Stdio::Null);
    mixed.stderr(Stdio::Inherit);
    let (pipes, map) = start(mixed, Stdio::MakePipe);
    assert!(pipes.stdin.is_none() && pipes.stdout.is_some() && pipes.stderr.is_none());
    assert_eq!(map, [1, PIPE_FD_TAG | 1, 0]);
    // This process has the reading end only.
    assert_eq!(kernel(|k| k.rings[0].ours), [true, false]);
    drop(pipes);

    let (pipes, map) = start(command(&[]), Stdio::MakePipe);
    assert_eq!(map, [0, 3, 5].map(|end| PIPE_FD_TAG | end));
    // It writes to the input and reads the two others.
    let ours = kernel(|k| [0, 1, 2].map(|ring: usize| k.rings[ring].ours));
    assert_eq!(ours, [[false, true], [true, false], [true, false]]);
    drop(pipes);
    assert_eq!(kernel(|k| k.open_ends()), 0);
}

#[test]
fn a_refused_spawn_leaves_no_pipe() {
    let _guard = fresh();
    kernel(|k| k.next = Some(Err(-14)));
    let error = output(&mut command(&[])).err().unwrap();
    assert_eq!(error.raw_os_error(), Some(-14));
    assert_eq!(kernel(|k| (k.open_ends(), k.spawned.len())), (0, 1));

    // Two of the three pipes can be made, so the kernel is not asked to start it.
    kernel(|k| k.room = Some(22));
    let others: Vec<_> = (0..20).map(|_| sys::pipe::pipe().unwrap()).collect();
    let error = command(&[]).spawn(Stdio::MakePipe, true).err().unwrap();
    assert_eq!(error.raw_os_error(), Some(ENOMEM as i32));
    assert_eq!(kernel(|k| (k.open_ends(), k.spawned.len())), (40, 1));
    drop(others);
    assert_eq!(kernel(|k| k.open_ends()), 0);
}

/// More than two pipes hold, and different for each stream.
fn text(stream: usize, capacity: usize) -> Vec<u8> {
    let bytes = (0..capacity * 2 + 1000).map(|n| (n % 251) as u8);
    bytes.map(|byte| byte ^ stream as u8).collect()
}

#[test]
fn output_takes_both_streams_in_any_order() {
    let _guard = fresh();
    for (large, capacity) in [(false, MIN_CAPACITY), (true, MAX_CAPACITY)] {
        kernel(|k| k.large = large);
        for order in [[1, 2, 1], [2, 1, 2]] {
            // Each time it fills one pipe while the other one is empty.
            prepare(
                0,
                0,
                order.map(|stream| Step::Write(stream, text(stream, capacity))),
            );
            let (status, stdout, stderr) = output(&mut command(&[])).unwrap();
            assert_eq!(status, ExitStatus::Exited(0));
            for (stream, got) in [(1, stdout), (2, stderr)] {
                let times = order.iter().filter(|&&other| other == stream).count();
                assert!(
                    got == text(stream, capacity).repeat(times),
                    "stream {stream}"
                );
            }
            assert_eq!(kernel(|k| k.maps.pop().unwrap()[0]), 1, "the input is null");
            assert_eq!(kernel(|k| k.open_ends()), 0);
        }
    }
}

#[test]
fn output_gives_the_status_and_only_what_is_piped() {
    let _guard = fresh();
    let print = |stream, text: &str| Step::Write(stream, text.into());
    prepare(3, 9, [print(1, "out"), print(2, "err")]);
    let mut one = command(&[]);
    one.stdout(Stdio::Null);
    let (status, stdout, stderr) = output(&mut one).unwrap();
    assert_eq!(status, ExitStatus::Exited(9));
    assert_eq!((&stdout[..], &stderr[..]), (&b""[..], &b"err"[..]));

    // An input that was asked for is closed at once, or this child would not end.
    prepare(0, 0, [Step::Copy]);
    let mut reads = command(&[]);
    reads.stdin(Stdio::MakePipe);
    assert_eq!(output(&mut reads).unwrap().1, b"");
    assert_eq!(kernel(|k| k.open_ends()), 0);
}

#[test]
fn a_pipe_carries_the_input_until_it_is_closed() {
    let _guard = fresh();
    prepare(0, 0, [Step::Copy]);
    let (mut process, pipes) = command(&[]).spawn(Stdio::MakePipe, true).unwrap();
    let (stdin, stdout) = (pipes.stdin.unwrap(), pipes.stdout.unwrap());
    assert_eq!(stdin.write(b"one").unwrap(), 3);
    assert_eq!(stdout.read(&mut [0; 8]).unwrap(), 3);
    assert_eq!(stdin.write(b"two").unwrap(), 3);
    assert_eq!(process.try_wait().unwrap(), None);
    drop(stdin);
    let (mut out, mut err) = (vec![1], Vec::new());
    read_output(stdout, &mut out, pipes.stderr.unwrap(), &mut err).unwrap();
    assert_eq!((&out[..], &err[..]), (&b"\x01two"[..], &b""[..]));
    assert_eq!(process.wait().unwrap(), ExitStatus::Exited(0));
}

#[test]
fn writing_to_a_child_that_has_ended_is_a_broken_pipe() {
    let _guard = fresh();
    prepare(0, 0, []);
    let mut command = command(&[]);
    command.stdin(Stdio::MakePipe);
    let (_process, pipes) = command.spawn(Stdio::Inherit, true).unwrap();
    thread::yield_now();
    let stdin: Pipe = pipes.stdin.unwrap();
    let error = stdin.write(b"x").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::BrokenPipe);
}

#[test]
fn a_slow_child_has_time_and_a_silent_one_is_an_error() {
    let _guard = fresh();
    let until = |seconds| Step::Until(Duration::from_secs(seconds));
    kernel(|k| k.sleep_at_least = Duration::from_secs(1));
    // Two minutes in all, but never a minute without a byte from one of them.
    let slow = [
        until(50),
        Step::Write(1, b"a".into()),
        until(100),
        Step::Write(2, b"b".into()),
        until(120),
    ];
    prepare(0, 0, slow);
    let (_, stdout, stderr) = output(&mut command(&[])).unwrap();
    assert_eq!((&stdout[..], &stderr[..]), (&b"a"[..], &b"b"[..]));

    let start = kernel(|k| k.clock);
    prepare(0, 0, [until(10_000)]);
    let error = output(&mut command(&[])).err().unwrap();
    assert_eq!(error.kind(), ErrorKind::TimedOut);
    // The limit is 60 s; the kill then waits for the end in polls of a second or two.
    let spent = kernel(|k| k.clock) - start;
    assert!(
        (Duration::from_secs(60)..=Duration::from_secs(62)).contains(&spent),
        "{spent:?}"
    );
    assert_eq!(kernel(|k| (k.open_ends(), k.kills)), (0, 1));
}

#[test]
fn a_refused_spawn_keeps_the_errno() {
    let _guard = fresh();
    for (errno, kind) in [
        (-14, ErrorKind::NotFound),
        (-13, ErrorKind::PermissionDenied),
        (-12, ErrorKind::OutOfMemory),
        (-11, ErrorKind::WouldBlock),
        (-7, ErrorKind::ArgumentListTooLong),
        (-8, ErrorKind::Uncategorized),
    ] {
        kernel(|k| k.next = Some(Err(errno)));
        let error = command(&[]).spawn(Stdio::Inherit, true).err().unwrap();
        let raw = error.raw_os_error().unwrap();
        assert_eq!((i64::from(raw), decode_error_kind(raw)), (errno, kind));
    }
}

#[test]
fn wait_asks_until_the_end_and_never_again() {
    let _guard = fresh();
    let mut process = child(8, 7);
    assert_eq!(process.wait().unwrap(), ExitStatus::Exited(7));
    assert_eq!(kernel(|k| k.waits), 9);
    // The pause grows, and stops growing.
    let sleeps = kernel(|k| k.sleeps.iter().map(|s| s.as_millis()).collect::<Vec<_>>());
    assert_eq!(sleeps, [1, 2, 4, 8, 16, 16, 16, 16]);
    // The pid may be another process's now.
    assert_eq!(process.wait().unwrap(), ExitStatus::Exited(7));
    assert_eq!(process.try_wait().unwrap(), Some(ExitStatus::Exited(7)));
    assert!(process.kill().is_ok());
    assert_eq!(kernel(|k| (k.waits, k.kills)), (9, 0));
}

#[test]
fn try_wait_does_not_wait() {
    let _guard = fresh();
    let mut process = child(1, 0);
    assert_eq!(process.try_wait().unwrap(), None);
    assert!(kernel(|k| k.sleeps.is_empty()));
    thread::sleep(std::time::Duration::ZERO);
    assert_eq!(process.try_wait().unwrap(), Some(ExitStatus::default()));
}

#[test]
fn only_status_zero_is_success() {
    let _guard = fresh();
    let zero = child(0, 0).wait().unwrap();
    assert!(zero.exit_ok().is_ok());
    assert_eq!(
        (zero.code(), zero.to_string().as_str()),
        (Some(0), "exit status: 0")
    );
    for code in [1, 101, 255] {
        let status = child(0, code).wait().unwrap();
        assert_eq!(status.code(), Some(code as i32));
        let error = status.exit_ok().unwrap_err();
        assert_eq!(error.code().map(|code| i64::from(code.get())), Some(code));
        let back: ExitStatus = error.into();
        assert_eq!(back, status);
    }
}

#[test]
fn a_killed_child_did_not_succeed() {
    let _guard = fresh();
    let mut process = child(100, 0);
    process.kill().unwrap();
    assert_eq!(process.try_wait().unwrap(), None, "it ends a little later");
    process.kill().unwrap();
    let status = process.wait().unwrap();
    assert_eq!((status, status.code()), (ExitStatus::Killed, None));
    assert_eq!(status.exit_ok().unwrap_err().code(), None);
    assert_eq!(status.to_string(), "killed");
    process.kill().unwrap();
    assert_eq!(process.wait().unwrap(), ExitStatus::Killed);
}

#[test]
fn killing_a_child_that_has_ended_keeps_its_status() {
    let _guard = fresh();
    for code in [0, 3] {
        let mut process = child(0, code);
        process.kill().unwrap();
        assert_eq!(process.wait().unwrap(), ExitStatus::Exited(code as u8));
    }
}

#[test]
fn a_refused_kill_is_an_error() {
    let _guard = fresh();
    let mut process = child(2, 0);
    kernel(|k| k.kill_refusal = Some(EPERM));
    assert_eq!(
        process.kill().unwrap_err().raw_os_error(),
        Some(EPERM as i32)
    );
    assert_eq!(
        process.wait().unwrap(),
        ExitStatus::Exited(0),
        "it was not killed"
    );
}

#[test]
fn a_status_out_of_range_is_an_error_and_stays_one() {
    let _guard = fresh();
    // A program of the store that could not be loaded.
    let mut process = child(1, -8);
    for _ in 0..2 {
        assert_eq!(process.wait().unwrap_err().raw_os_error(), Some(-8));
        assert_eq!(process.try_wait().unwrap_err().raw_os_error(), Some(-8));
    }
    assert_eq!(kernel(|k| k.waits), 2);
    for code in [256, 512, i64::MAX, i64::MIN] {
        assert_eq!(
            child(0, code).wait().unwrap_err().kind(),
            ErrorKind::InvalidData
        );
    }
}
