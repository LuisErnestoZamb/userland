//! Host proof for the exact generated pipe backend (patch `0019`) over a fake
//! kernel that models `kernel/src/userland/pipe.rs`: calls that never wait, over
//! eight rings of 4096 bytes. The two ends are used by real threads.

#![feature(core_io_borrowed_buf)]
#![allow(dead_code)]

use std::collections::VecDeque;
use std::io::{BorrowedBuf, ErrorKind};
use std::mem::MaybeUninit;
use std::sync::mpsc;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub use std::time;

/// std's `io`, plus the crate-internal `const_error!` the backends use.
pub mod io {
    pub use std::io::{BorrowedCursor, Error, ErrorKind, IoSlice, IoSliceMut, Result};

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
        crate::kernel(|k| k.sleeps += 1);
        std::thread::sleep(pause);
    }
}

mod sys;
use sys::pipe::reemplazo::{Pipe, pipe};

const EINVAL: i64 = -1;
const EAGAIN: i64 = -11;
const EPERM: i64 = -13;

const PIPE_FD_TAG: u64 = 0x8000_0000;
const PIPE_CAP: usize = 4096;
const MAX_PIPES: usize = 8;
const MAX_IO_LEN: u64 = 64 * 1024;

#[derive(Default)]
struct Ring {
    bytes: VecDeque<u8>,
    /// The reading end and the writing end.
    open: [bool; 2],
}

#[derive(Default)]
struct Kernel {
    rings: [Ring; MAX_PIPES],
    calls: usize,
    /// Closing an end that is not open.
    bad_closes: usize,
    yields: u32,
    sleeps: u32,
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
        if nr == 60 {
            if a2 != 16 {
                return EINVAL;
            }
            let Some(index) = k.rings.iter().position(|ring| ring.open == [false; 2]) else {
                return EPERM;
            };
            k.rings[index] = Ring {
                bytes: VecDeque::new(),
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
            13 if ring.bytes.len() == PIPE_CAP => EAGAIN,
            13 => {
                let count = (PIPE_CAP - ring.bytes.len()).min(a3 as usize);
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
    let _guard = fresh();
    let (reader, writer) = pipe().unwrap();
    // As much as fits, and no error.
    assert_eq!(writer.write(&[7; PIPE_CAP + 1]).unwrap(), PIPE_CAP);
    let writing = in_time(move || (writer.write(b"xy").unwrap(), writer));
    std::thread::sleep(LATER);
    assert!(writing.try_recv().is_err(), "a full pipe took more");
    assert_eq!(reader.read(&mut [0; 1]).unwrap(), 1);
    assert_eq!(writing.recv_timeout(LIMIT).unwrap().0, 1);
}

#[test]
fn a_write_without_a_reader_is_a_broken_pipe() {
    let _guard = fresh();
    let (reader, writer) = pipe().unwrap();
    drop(reader);
    assert_eq!(
        writer.write(b"x").unwrap_err().kind(),
        ErrorKind::BrokenPipe
    );

    // Also for one that waits already.
    let (reader, writer) = pipe().unwrap();
    write_all(&writer, &[0; PIPE_CAP]).unwrap();
    let writing = in_time(move || writer.write(b"x").unwrap_err().kind());
    std::thread::sleep(LATER);
    drop(reader);
    assert_eq!(writing.recv_timeout(LIMIT).unwrap(), ErrorKind::BrokenPipe);
}

#[test]
fn a_ninth_pipe_is_refused_until_one_is_closed() {
    let _guard = fresh();
    let mut pipes: Vec<_> = (0..MAX_PIPES).map(|_| pipe().unwrap()).collect();
    assert_eq!(pipe().unwrap_err().raw_os_error(), Some(EPERM as i32));
    drop(pipes.pop());
    pipes.push(pipe().unwrap());
    drop(pipes);
    assert_eq!((open_ends(), kernel(|k| k.bad_closes)), (0, 0));
}

#[test]
fn an_end_cannot_be_duplicated() {
    let _guard = fresh();
    let (reader, writer) = pipe().unwrap();
    for end in [&reader, &writer] {
        assert_eq!(end.try_clone().unwrap_err().kind(), ErrorKind::Unsupported);
    }
    assert_eq!(open_ends(), 2);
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
    let _guard = fresh();
    let (reader, writer) = pipe().unwrap();
    let mut large = vec![5; MAX_IO_LEN as usize + 1];
    assert_eq!(writer.write(&large).unwrap(), PIPE_CAP);
    assert_eq!(reader.read(&mut large).unwrap(), PIPE_CAP);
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
