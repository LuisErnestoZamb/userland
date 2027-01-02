//! Host proof for the exact generated pipe backend (patches `0019` to `0021`, and
//! `0034` and `0035`)
//! over a fake kernel that models `kernel/src/userland/pipe.rs`: calls that never
//! wait, over rings of 4096 bytes, as many as there is memory for. The two ends are used by real threads.
//!
//! The standard streams are here too, as a child has them that was started with
//! pipes: the console's `write` (0) and `read` (4) then reach those pipes.

#![feature(core_io_borrowed_buf)]
#![allow(dead_code)]

use std::collections::VecDeque;
use std::io::{BorrowedBuf, ErrorKind};
use std::mem::MaybeUninit;
pub use std::sync;
use std::sync::mpsc;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The clock, which a test can make faster than the real one.
pub mod time {
    pub use std::time::Duration;

    pub struct Instant(std::time::Instant, Duration);

    impl Instant {
        pub fn now() -> Self {
            Self(std::time::Instant::now(), crate::kernel(|k| k.skipped))
        }

        pub fn elapsed(&self) -> Duration {
            self.0.elapsed() + crate::kernel(|k| k.skipped) - self.1
        }
    }
}

/// std's `io`, plus the crate-internal `const_error!` the backends use.
pub mod io {
    pub use std::io::{BorrowedCursor, Error, ErrorKind, IoSlice, IoSliceMut, Read, Result, Write};

    macro_rules! const_error {
        ($kind:expr, $message:expr $(,)?) => {
            std::io::Error::new($kind, $message)
        };
    }
    pub(crate) use const_error;
}

/// The real ones, counted.
pub mod thread {
    pub fn yield_now() {
        crate::kernel(|k| k.yields += 1);
        std::thread::yield_now();
    }

    pub fn sleep(pause: std::time::Duration) {
        crate::kernel(|k| {
            k.sleeps += 1;
            k.skipped += k.skip;
        });
        std::thread::sleep(pause);
    }
}

mod sys;
use io::{Read, Write};
use sys::pipe::reemplazo::{Pipe, pipe, read_both};
use sys::stdio::reemplazo::{Stderr, Stdin, Stdout};

const EINVAL: i64 = -1;
const EAGAIN: i64 = -11;
const ENOMEM: i64 = -12;
const EPERM: i64 = -13;

const PIPE_FD_TAG: u64 = 0x8000_0000;
/// What a pipe of the kernel holds: from the least to the most, by the memory that
/// is free when it is made.
const MIN_CAPACITY: usize = 4096;
const MAX_CAPACITY: usize = 65_536;
const MAX_IO_LEN: u64 = 64 * 1024;

#[derive(Default)]
struct Ring {
    bytes: VecDeque<u8>,
    capacity: usize,
    /// The reading end and the writing end.
    open: [bool; 2],
}

#[derive(Default)]
struct Kernel {
    /// By number. The place of a closed one is used again.
    rings: Vec<Ring>,
    /// How many pipes there is memory for; `None` for as many as asked.
    room: Option<usize>,
    /// The new pipes are of the largest capacity, and not of the least.
    large: bool,
    calls: usize,
    /// Closing an end that is not open.
    bad_closes: usize,
    yields: u32,
    sleeps: u32,
    /// The pipe ends that are 0, 1 and 2.
    streams: [Option<u64>; 3],
    /// What each sleep adds to the clock, and the sum.
    skip: Duration,
    skipped: Duration,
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

/// Run `test` with pipes of the least and of the largest capacity.
fn with_each_capacity(test: impl Fn(usize)) {
    for (large, capacity) in [(false, MIN_CAPACITY), (true, MAX_CAPACITY)] {
        let _guard = fresh();
        kernel(|k| k.large = large);
        test(capacity);
    }
}

fn open_ends() -> usize {
    kernel(|k| {
        k.rings
            .iter()
            .flat_map(|ring| ring.open)
            .filter(|&open| open)
            .count()
    })
}

#[unsafe(no_mangle)]
extern "C" fn reemplazo_harness_syscall(nr: u64, a1: u64, a2: u64, a3: u64, _a4: u64) -> i64 {
    kernel(|k| {
        k.calls += 1;
        let (nr, a1) = match (nr, a1) {
            (4, 0) => (12, k.streams[0].expect("no console here")),
            (0, 1 | 2) => (13, k.streams[a1 as usize].expect("no console here")),
            (0 | 4, _) => return EINVAL,
            other => other,
        };
        if nr == 60 {
            if a2 != 16 {
                return EINVAL;
            }
            let is_free = |ring: &Ring| ring.open == [false; 2];
            let used = k.rings.iter().filter(|ring| !is_free(ring)).count();
            if k.room.is_some_and(|room| used >= room) {
                return ENOMEM;
            }
            let index = k.rings.iter().position(is_free).unwrap_or(used);
            if index == k.rings.len() {
                k.rings.push(Ring::default());
            }
            k.rings[index] = Ring {
                bytes: VecDeque::new(),
                capacity: if k.large { MAX_CAPACITY } else { MIN_CAPACITY },
                open: [true; 2],
            };
            let fd = PIPE_FD_TAG | (index as u64) << 1;
            // SAFETY: the backend's live buffer of the 16 bytes that it passed.
            unsafe { (a1 as *mut [u64; 2]).write_unaligned([fd, fd | 1]) };
            return 0;
        }
        let end = (a1 & 1) as usize;
        let ring = &mut k.rings[((a1 - PIPE_FD_TAG) >> 1) as usize];
        if !ring.open[end] {
            k.bad_closes += usize::from(nr == 11);
            return EINVAL;
        }
        match nr {
            11 => {
                ring.open[end] = false;
                0
            }
            12 | 13 if end as u64 != nr - 12 => EPERM,
            12 | 13 if a3 > MAX_IO_LEN => EINVAL,
            12 if ring.bytes.is_empty() => {
                if ring.open[1] {
                    EAGAIN
                } else {
                    0
                }
            }
            12 => {
                let count = ring.bytes.len().min(a3 as usize);
                // SAFETY: the backend's live buffer of `a3` bytes.
                let out = unsafe { std::slice::from_raw_parts_mut(a2 as *mut u8, count) };
                out.iter_mut()
                    .for_each(|byte| *byte = ring.bytes.pop_front().unwrap());
                count as i64
            }
            13 if !ring.open[0] => EPERM,
            13 if ring.bytes.len() == ring.capacity => EAGAIN,
            13 => {
                let count = (ring.capacity - ring.bytes.len()).min(a3 as usize);
                // SAFETY: as above.
                ring.bytes
                    .extend(unsafe { std::slice::from_raw_parts(a2 as *const u8, count) });
                count as i64
            }
            _ => panic!("system call {nr}"),
        }
    })
}

/// Run `f` in a thread and give its result, or fail if it takes too long.
fn in_time<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> mpsc::Receiver<T> {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || sender.send(f()));
    receiver
}

const LIMIT: Duration = Duration::from_secs(10);
const LATER: Duration = Duration::from_millis(100);

fn write_all(pipe: &Pipe, mut bytes: &[u8]) -> io::Result<()> {
    while !bytes.is_empty() {
        let written = pipe.write(bytes)?;
        assert_ne!(written, 0, "a write of nothing");
        bytes = &bytes[written..];
    }
    Ok(())
}

#[test]
fn bytes_cross_in_order_between_threads() {
    let _guard = fresh();
    let (reader, writer) = pipe().unwrap();
    let sent: Vec<u8> = (0..100_000_u32).map(|n| (n % 251) as u8).collect();
    let copy = sent.clone();
    let writing = in_time(move || write_all(&writer, &copy));
    let reading = in_time(move || {
        let mut got = vec![1];
        (reader.read_to_end(&mut got).unwrap(), got)
    });
    writing.recv_timeout(LIMIT).unwrap().unwrap();
    let (count, got) = reading.recv_timeout(LIMIT).unwrap();
    assert_eq!(count, sent.len());
    assert!(
        got[0] == 1 && got[1..] == sent,
        "it adds to what the vector has"
    );
    assert_eq!((open_ends(), kernel(|k| k.bad_closes)), (0, 0));
}

#[test]
fn a_read_waits_for_the_writer_asleep() {
    let _guard = fresh();
    let (reader, writer) = pipe().unwrap();
    let start = Instant::now();
    let reading = in_time(move || {
        let mut buf = [0; 8];
        let count = reader.read(&mut buf).unwrap();
        (buf[..count].to_vec(), reader.read(&mut buf).unwrap())
    });
    std::thread::sleep(LATER);
    assert!(reading.try_recv().is_err(), "an empty pipe is not its end");
    write_all(&writer, b"late").unwrap();
    drop(writer);
    assert_eq!(reading.recv_timeout(LIMIT).unwrap(), (b"late".to_vec(), 0));
    assert!(start.elapsed() >= LATER);
    // Two waits, each with its own few turns; the rest of the time it slept.
    let (yields, sleeps) = kernel(|k| (k.yields, k.sleeps));
    assert!(
        yields <= 64 && sleeps > 0,
        "{yields} yields, {sleeps} sleeps"
    );
}

#[test]
fn what_was_written_comes_before_the_end() {
    let _guard = fresh();
    let (reader, writer) = pipe().unwrap();
    write_all(&writer, b"abc").unwrap();
    drop(writer);
    let mut buf = [0; 2];
    assert_eq!((reader.read(&mut buf).unwrap(), buf), (2, *b"ab"));
    assert_eq!((reader.read(&mut buf).unwrap(), buf[0]), (1, b'c'));
    assert_eq!(reader.read(&mut buf).unwrap(), 0);
}

#[test]
fn a_write_waits_for_room() {
    with_each_capacity(|capacity| {
        let (reader, writer) = pipe().unwrap();
        // As much as fits, and no error.
        assert_eq!(writer.write(&vec![7; capacity + 1]).unwrap(), capacity);
        let writing = in_time(move || (writer.write(b"xy").unwrap(), writer));
        std::thread::sleep(LATER);
        assert!(writing.try_recv().is_err(), "a full pipe took more");
        assert_eq!(reader.read(&mut [0; 1]).unwrap(), 1);
        assert_eq!(writing.recv_timeout(LIMIT).unwrap().0, 1);
    });
}

#[test]
fn a_write_without_a_reader_is_a_broken_pipe() {
    with_each_capacity(|capacity| {
        let (reader, writer) = pipe().unwrap();
        drop(reader);
        assert_eq!(
            writer.write(b"x").unwrap_err().kind(),
            ErrorKind::BrokenPipe
        );

        // Also for one that waits already.
        let (reader, writer) = pipe().unwrap();
        write_all(&writer, &vec![0; capacity]).unwrap();
        let writing = in_time(move || writer.write(b"x").unwrap_err().kind());
        std::thread::sleep(LATER);
        drop(reader);
        assert_eq!(writing.recv_timeout(LIMIT).unwrap(), ErrorKind::BrokenPipe);
    });
}

#[test]
fn only_memory_limits_the_number_of_pipes() {
    let _guard = fresh();
    kernel(|k| k.room = Some(300));
    let mut pipes: Vec<_> = (0..300).map(|_| pipe().unwrap()).collect();
    for (number, (_, writer)) in pipes.iter().enumerate() {
        write_all(writer, &(number as u32).to_le_bytes()).unwrap();
    }
    assert_eq!(pipe().unwrap_err().raw_os_error(), Some(ENOMEM as i32));

    // Those that exist go on: one that is full waits, and one without a reader
    // is broken.
    let (reader, writer) = pipes.pop().unwrap();
    write_all(&writer, &[7; MIN_CAPACITY - 4]).unwrap();
    let writing = in_time(move || (writer.write(b"x").unwrap(), writer));
    std::thread::sleep(LATER);
    assert!(writing.try_recv().is_err(), "a full pipe took more");
    assert_eq!(reader.read(&mut [0; 4]).unwrap(), 4);
    let (written, writer) = writing.recv_timeout(LIMIT).unwrap();
    assert_eq!(written, 1);
    drop(reader);
    let error = writer.write(b"x").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::BrokenPipe);

    // What a closed one had is for the next.
    assert_eq!(pipe().unwrap_err().raw_os_error(), Some(ENOMEM as i32));
    drop(writer);
    let last = pipe().unwrap();
    assert_eq!(pipe().unwrap_err().raw_os_error(), Some(ENOMEM as i32));
    drop(last);
    for (number, (reader, _)) in pipes.iter().enumerate() {
        let mut bytes = [0; 8];
        assert_eq!(reader.read(&mut bytes).unwrap(), 4);
        assert_eq!(bytes[..4], (number as u32).to_le_bytes());
    }
    drop(pipes);
    assert_eq!((open_ends(), kernel(|k| k.bad_closes)), (0, 0));
}

#[test]
fn an_end_is_open_until_its_last_clone_is_dropped() {
    let _guard = fresh();
    let (reader, writer) = pipe().unwrap();
    let (other_reader, other_writer) = (reader.try_clone().unwrap(), writer.try_clone().unwrap());
    assert_eq!(
        (other_reader.fd(), other_writer.fd()),
        (reader.fd(), writer.fd())
    );
    assert_eq!(open_ends(), 2);
    write_all(&writer, b"one ").unwrap();
    drop((reader, writer));
    assert_eq!(open_ends(), 2);
    write_all(&other_writer, b"two").unwrap();
    drop(other_writer);
    let mut got = Vec::new();
    other_reader.read_to_end(&mut got).unwrap();
    assert_eq!(got, b"one two");
    drop(other_reader);
    assert_eq!((open_ends(), kernel(|k| k.bad_closes)), (0, 0));
}

#[test]
fn an_empty_buffer_does_not_wait() {
    let _guard = fresh();
    let (reader, writer) = pipe().unwrap();
    let before = kernel(|k| k.calls);
    assert_eq!(reader.read(&mut []).unwrap(), 0);
    assert_eq!(reader.read_vectored(&mut []).unwrap(), 0);
    assert_eq!(writer.write(&[]).unwrap(), 0);
    assert_eq!(writer.write_vectored(&[]).unwrap(), 0);
    assert_eq!(kernel(|k| k.calls), before);
}

#[test]
fn a_buffer_over_the_kernels_limit_is_cut() {
    with_each_capacity(|capacity| {
        let (reader, writer) = pipe().unwrap();
        let mut large = vec![5; MAX_IO_LEN as usize + 1];
        assert_eq!(writer.write(&large).unwrap(), capacity);
        assert_eq!(reader.read(&mut large).unwrap(), capacity);
    });
}

#[test]
fn the_other_forms_of_read_and_write() {
    let _guard = fresh();
    let (reader, writer) = pipe().unwrap();
    let parts = [io::IoSlice::new(b""), io::IoSlice::new(b"abcdef")];
    assert_eq!(writer.write_vectored(&parts).unwrap(), 6);

    let mut first = [0; 2];
    let mut parts = [
        io::IoSliceMut::new(&mut []),
        io::IoSliceMut::new(&mut first),
    ];
    assert_eq!(reader.read_vectored(&mut parts).unwrap(), 2);
    assert_eq!(&first, b"ab");

    let mut storage = [MaybeUninit::<u8>::uninit(); 3];
    let mut buf = BorrowedBuf::from(&mut storage[..]);
    reader.read_buf(buf.unfilled()).unwrap();
    assert_eq!(buf.filled(), b"cde");
}

#[test]
fn an_unexpected_errno_is_kept() {
    let _guard = fresh();
    let (reader, writer) = pipe().unwrap();
    // The wrong end: reading it is `EPERM`, and that is no broken pipe.
    assert_eq!(
        writer.read(&mut [0]).unwrap_err().raw_os_error(),
        Some(EPERM as i32)
    );
    kernel(|k| k.rings[0].open = [false; 2]);
    assert_eq!(
        writer.write(b"x").unwrap_err().raw_os_error(),
        Some(EINVAL as i32)
    );
    drop((reader, writer));
}

/// Make the ends of a new pipe the streams of this process: 0, and 1 and 2.
fn as_streams() -> (Pipe, Pipe) {
    let ends = pipe().unwrap();
    // The pipe is the first one, so these are its descriptors.
    kernel(|k| k.streams = [0, 1, 1].map(|end| Some(PIPE_FD_TAG | end)));
    ends
}

#[test]
fn printing_to_a_full_pipe_waits_for_the_reader() {
    with_each_capacity(|capacity| {
        let (reader, writer) = as_streams();
        write_all(&writer, &vec![7; capacity]).unwrap();
        // More than the pipe holds, and more than one call to the kernel takes.
        let text = "año nuevo\n".repeat(8000);
        let copy = text.clone();
        let printing = in_time(move || {
            Stdout::new().write_all(copy.as_bytes())?;
            Stderr::new().write_all(b"end")
        });
        std::thread::sleep(LATER);
        assert!(printing.try_recv().is_err(), "a full pipe took more");
        let (yields, sleeps) = kernel(|k| (k.yields, k.sleeps));
        assert!(yields > 0 && sleeps > 0, "{yields} yields, {sleeps} sleeps");

        let mut got = Vec::new();
        let mut chunk = [0; 1000];
        while got.len() < capacity + text.len() + 3 {
            let count = reader.read(&mut chunk).unwrap();
            got.extend_from_slice(&chunk[..count]);
        }
        printing.recv_timeout(LIMIT).unwrap().unwrap();
        assert!(got[..capacity] == vec![7; capacity]);
        assert!(got[capacity..] == [text.as_bytes(), b"end"].concat());
    });
}

#[test]
fn a_short_print_gives_its_count_without_waiting() {
    with_each_capacity(|capacity| {
        let (reader, _writer) = as_streams();
        let printed = Stdout::new().write(&vec![7; capacity + 1]).unwrap();
        assert_eq!(printed, capacity);
        assert_eq!(kernel(|k| (k.yields, k.sleeps)), (0, 0));
        // The errno that ended it is the next call's.
        drop(reader);
        let error = Stdout::new().write(b"x").unwrap_err();
        assert_eq!(error.kind(), ErrorKind::BrokenPipe);
    });
}

#[test]
fn printing_without_a_reader_is_a_broken_pipe() {
    let _guard = fresh();
    let (reader, writer) = as_streams();
    drop(reader);
    let errors = [
        Stdout::new().write_all(b"x").unwrap_err(),
        Stderr::new().write_all(b"x").unwrap_err(),
        writer.write(b"x").unwrap_err(),
    ];
    for error in errors {
        assert_eq!(error.kind(), ErrorKind::BrokenPipe);
        // `println!` panics with this after "failed printing to stdout: ".
        assert_eq!(error.to_string(), "the reading end of the pipe is closed");
    }
}

/// Read both pipes in a thread, as `Command::output` does.
fn reading_both(first: Pipe, second: Pipe) -> mpsc::Receiver<[Vec<u8>; 2]> {
    in_time(move || {
        let mut bufs = [vec![1], vec![2]];
        let [one, two] = &mut bufs;
        read_both((Some(first), one), (Some(second), two)).unwrap();
        bufs
    })
}

#[test]
fn two_full_pipes_are_read_at_once() {
    with_each_capacity(|capacity| {
        // One writer, which goes on only if the pipe that it fills is read, while
        // the other one is empty and open.
        for order in [[0, 1, 0], [1, 0, 1]] {
            let (ends, writers): (Vec<_>, Vec<_>) = (0..2).map(|_| pipe().unwrap()).unzip();
            let writing = in_time(move || {
                for index in order {
                    write_all(&writers[index], &vec![index as u8; capacity * 2 + 1]).unwrap();
                }
            });
            let [first, second] = <[Pipe; 2]>::try_from(ends).unwrap();
            let got = reading_both(first, second).recv_timeout(LIMIT).unwrap();
            writing.recv_timeout(LIMIT).unwrap();
            for (index, got) in got.iter().enumerate() {
                let times = order.iter().filter(|&&other| other == index).count();
                assert_eq!(got[0], index as u8 + 1, "it adds to what the vector has");
                assert_eq!(got[1..], vec![index as u8; (capacity * 2 + 1) * times]);
            }
        }
        assert_eq!((open_ends(), kernel(|k| k.bad_closes)), (0, 0));
    });
}

#[test]
fn the_end_of_one_pipe_is_not_the_end_of_the_other() {
    let _guard = fresh();
    for first_ends in [true, false] {
        let ((one, ends), (two, goes_on)) = (pipe().unwrap(), pipe().unwrap());
        let reading = if first_ends {
            reading_both(one, two)
        } else {
            reading_both(two, one)
        };
        write_all(&ends, b"short").unwrap();
        drop(ends);
        std::thread::sleep(LATER);
        assert!(reading.try_recv().is_err(), "the other one is open");
        write_all(&goes_on, b"late").unwrap();
        drop(goes_on);
        let [mut one, mut two] = reading.recv_timeout(LIMIT).unwrap();
        if !first_ends {
            std::mem::swap(&mut one, &mut two);
        }
        assert_eq!((&one[1..], &two[1..]), (&b"short"[..], &b"late"[..]));
    }
    assert_eq!((open_ends(), kernel(|k| k.bad_closes)), (0, 0));
}

#[test]
fn the_input_waits_for_the_writer() {
    let _guard = fresh();
    let (_reader, writer) = as_streams();
    let reading = in_time(|| {
        let mut got = String::new();
        Stdin::new().read_to_string(&mut got).map(|_| got)
    });
    std::thread::sleep(LATER);
    assert!(reading.try_recv().is_err(), "an empty pipe is not its end");
    write_all(&writer, b"late").unwrap();
    drop(writer);
    assert_eq!(reading.recv_timeout(LIMIT).unwrap().unwrap(), "late");
}

#[test]
fn a_wait_without_an_answer_ends_in_an_error() {
    with_each_capacity(|capacity| {
        let (reader, writer) = as_streams();
        kernel(|k| k.skip = Duration::from_secs(1));
        let waiting = in_time(move || {
            let mut kinds = vec![
                reader.read(&mut [0]).unwrap_err().kind(),
                Stdin::new().read(&mut [0]).unwrap_err().kind(),
            ];
            // Each wait has all of its time, and no more: 60 sleeps of a second.
            assert_eq!(kernel(|k| k.sleeps), 2 * 60);
            write_all(&writer, &vec![7; capacity]).unwrap();
            kinds.push(writer.write(b"x").unwrap_err().kind());
            kinds.push(Stdout::new().write(b"x").unwrap_err().kind());
            (kinds, reader, writer)
        });
        let (kinds, reader, writer) = waiting.recv_timeout(LIMIT).unwrap();
        assert_eq!(kinds, [ErrorKind::TimedOut; 4]);
        // Nothing was lost or added, and the pipe still works.
        assert_eq!(reader.read(&mut vec![0; capacity]).unwrap(), capacity);
        assert_eq!(writer.write(b"y").unwrap(), 1);
        assert_eq!(reader.read(&mut [0; 8]).unwrap(), 1);
    });
}
