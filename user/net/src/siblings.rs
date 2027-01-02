//! Issue #66: two threads of one program in the same tables of the kernel (files,
//! memory and connections) do not clobber each other, also when one of them waits
//! inside a system call for something that the other one takes away.

use core::ptr::NonNull;
use core::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering::SeqCst};

use userlib as sys;

use super::threads::new_stack;
use super::{MAX_POLLS, OP_MS, PEER, PEER_PORT, REPLY, REQUEST, STATUS, contains, expect};

const PAGE: usize = 4096;

/// A thread that runs `entry(arg)`, and its stack.
struct Worker(u32, sys::ThreadStack);

impl Worker {
    fn start(entry: extern "C" fn(u64) -> !, arg: u64) -> Self {
        let stack = new_stack();
        let tid = stack.start(entry, arg);
        expect(tid > 0, b"sibling thread refused");
        Worker(tid as u32, stack)
    }

    /// Its exit code, once it has ended.
    fn join(self) -> i64 {
        let mut code = -1;
        expect(sys::thread_join(self.0, &mut code) == 0, b"sibling join");
        expect(self.1.release() == 0, b"sibling stack unmap");
        code
    }
}

pub fn prove() {
    for round in 1..=ROUNDS {
        prove_an_unmapped_buffer(round);
        prove_a_closed_descriptor(round);
        prove_a_file_written_anew(round);
    }
    expect(sys::fs_unlink(COLD) == 0, b"sibling file unlink");
    sys::write_str("USER_THREADS_WAIT_OK\n");
    prove_memory();
    sys::write_str("USER_THREADS_MEM_OK\n");
    prove_listeners();
    sys::write_str("USER_THREADS_SOCK_OK\n");
    prove_a_connection();
    sys::write_str("USER_THREADS_CONN_OK\n");
}

// --- A read that waits for the disk -----------------------------------------

const COLD: &[u8] = b"/SIBLING.DAT";
/// The most that a file can have: eight chunks for the kernel, which lets the
/// others run after each.
const COLD_BYTES: usize = 32 * 1024;
const ROUNDS: u8 = 3;

/// What [`reader`] reads with, and whether it is about to.
static FD: AtomicI64 = AtomicI64::new(0);
static BUFFER: AtomicUsize = AtomicUsize::new(0);
static READS: AtomicBool = AtomicBool::new(false);

/// Write all of the file. The last descriptor on it is closed here, so its bytes
/// are only on the disk afterwards.
fn write_cold(flags: u64, fill: u8) {
    let fd = sys::fs_open(COLD, sys::O_RDWR | flags);
    expect(fd > 0, b"sibling file open");
    let block = [fill; PAGE];
    for _ in 0..COLD_BYTES / PAGE {
        expect(
            sys::fs_write(fd, &block) == PAGE as i64,
            b"sibling file write",
        );
    }
    expect(sys::fs_close(fd) == 0, b"sibling file close");
}

/// All of the file is `fill`, as the disk has it.
fn expect_cold(fill: u8) {
    let fd = sys::fs_open(COLD, sys::O_RDONLY);
    expect(fd > 0, b"sibling file reopen");
    let mut block = [0u8; PAGE];
    for _ in 0..COLD_BYTES / PAGE {
        expect(
            sys::fs_read(fd, &mut block) == PAGE as i64,
            b"sibling file read",
        );
        expect(
            block.iter().all(|byte| *byte == fill),
            b"a file has bytes of its old contents",
        );
    }
    expect(sys::fs_close(fd) == 0, b"sibling file close after read");
}

/// One read of the first page of the file into [`BUFFER`]. What the kernel said.
extern "C" fn reader(_: u64) -> ! {
    let buffer = BUFFER.load(SeqCst) as *mut u8;
    // SAFETY: a page that `start_reader` mapped for this thread. Nobody else
    // reads or writes it before this thread has ended, and nothing here touches
    // it: main may unmap it during the call, which the kernel has to refuse.
    let buffer = unsafe { core::slice::from_raw_parts_mut(buffer, PAGE) };
    READS.store(true, SeqCst);
    sys::thread_exit(sys::fs_read(FD.load(SeqCst), buffer))
}

/// A thread that reads the cold file. It returns when main has the processor
/// again after that began: the read is in the middle of its load, unless the
/// timer came in just before it.
fn start_reader() -> (Worker, NonNull<u8>) {
    let fd = sys::fs_open(COLD, sys::O_RDONLY);
    expect(fd > 0, b"sibling file open to read");
    let Ok(buffer) = sys::mmap(PAGE) else {
        super::die(b"sibling buffer refused");
    };
    FD.store(fd, SeqCst);
    BUFFER.store(buffer.as_ptr() as usize, SeqCst);
    READS.store(false, SeqCst);
    let worker = Worker::start(reader, 0);
    // No system call: main is ready as soon as the read lets somebody run.
    while !READS.load(SeqCst) {
        core::hint::spin_loop();
    }
    (worker, buffer)
}

/// The buffer goes while the read waits. The kernel must not write there: that
/// would be a page fault of its own, and the end of the machine.
fn prove_an_unmapped_buffer(round: u8) {
    write_cold(sys::O_CREAT | sys::O_TRUNC, round);
    let (worker, buffer) = start_reader();
    expect(sys::munmap(buffer, PAGE) == 0, b"sibling buffer unmap");
    expect(
        worker.join() == sys::EFAULT,
        b"a read into memory that a sibling unmapped",
    );
    expect(sys::fs_close(FD.load(SeqCst)) == 0, b"sibling reader close");
    expect_cold(round);
}

/// The descriptor goes while the read waits.
fn prove_a_closed_descriptor(round: u8) {
    write_cold(sys::O_TRUNC, round);
    let (worker, buffer) = start_reader();
    expect(
        sys::fs_close(FD.load(SeqCst)) == 0,
        b"sibling closes the fd",
    );
    expect(
        worker.join() == sys::EINVAL,
        b"a read from a descriptor that a sibling closed",
    );
    expect(sys::munmap(buffer, PAGE) == 0, b"sibling buffer unmap");
    expect_cold(round);
}

/// The file gets other bytes, as many, while the read waits. Whatever that read
/// answers, the file is then what was written last, and has nothing of what the
/// load had brought until then.
fn prove_a_file_written_anew(round: u8) {
    write_cold(sys::O_TRUNC, round);
    let (worker, buffer) = start_reader();
    write_cold(sys::O_TRUNC, !round);
    expect(worker.join() >= 0, b"a read beside a sibling that writes");
    // With the last descriptor the bytes leave the memory.
    expect(sys::fs_close(FD.load(SeqCst)) == 0, b"sibling reader close");
    expect(sys::munmap(buffer, PAGE) == 0, b"sibling buffer unmap");
    expect_cold(!round);
}

// --- Memory and listeners ---------------------------------------------------

/// A `yield` may last a tick, and the lane has a minute for everything.
const STEPS: u64 = 60;

/// Map two pages, write this thread's own number in them, let the other one run,
/// and read them back: no page may be in two mappings.
extern "C" fn maps(me: u64) -> ! {
    for step in 0..STEPS {
        let Ok(memory) = sys::mmap(2 * PAGE) else {
            sys::thread_exit(81);
        };
        let words = memory.as_ptr().cast::<u64>();
        let mark = me << 32 | step;
        for at in [0, PAGE / 8 - 1, PAGE / 8, 2 * PAGE / 8 - 1] {
            // SAFETY: a word of the two zeroed pages that the kernel has just
            // mapped for this thread, aligned to a page. Only it has the address.
            let fresh = unsafe { words.add(at).read_volatile() } == 0;
            if !fresh {
                sys::thread_exit(82);
            }
            // SAFETY: as above.
            unsafe { words.add(at).write_volatile(mark) };
        }
        let _ = sys::yield_now();
        for at in [0, PAGE / 8 - 1, PAGE / 8, 2 * PAGE / 8 - 1] {
            // SAFETY: as above; they are released only below.
            if unsafe { words.add(at).read_volatile() } != mark {
                sys::thread_exit(83);
            }
        }
        if sys::munmap(memory, 2 * PAGE) != 0 {
            sys::thread_exit(84);
        }
    }
    sys::thread_exit(0)
}

/// Open a listener, give it this thread's own port and close it. Each has the
/// answers that it would have alone.
extern "C" fn listens(me: u64) -> ! {
    let port = 7100 + me as u16;
    for _ in 0..STEPS {
        let handle = sys::sock_open();
        if handle <= 0 {
            sys::thread_exit(85);
        }
        if sys::sock_bind(handle, &[0; 4], port) != 0 {
            sys::thread_exit(86);
        }
        let _ = sys::yield_now();
        if sys::sock_close2(handle) != 0 {
            sys::thread_exit(87);
        }
        // The handle is over, whatever the other one opened meanwhile.
        if sys::sock_close2(handle) != sys::EINVAL {
            sys::thread_exit(88);
        }
    }
    sys::thread_exit(0)
}

fn prove_memory() {
    let two = [1, 2].map(|me| Worker::start(maps, me));
    for worker in two {
        expect(worker.join() == 0, b"two threads that map memory");
    }
}

fn prove_listeners() {
    let two = [1, 2].map(|me| Worker::start(listens, me));
    for worker in two {
        expect(worker.join() == 0, b"two threads with listeners");
    }
}

// --- One connection ---------------------------------------------------------

/// Send the request on the connection `handle`, which main reads from.
extern "C" fn sends(handle: u64) -> ! {
    let deadline = sys::time() + OP_MS;
    loop {
        match sys::sock_send(handle as i64, REQUEST) {
            // The other one is in the middle of its turn with the network.
            sys::EAGAIN if sys::time() < deadline => {
                let _ = sys::yield_now();
            }
            sent => sys::thread_exit(sent),
        }
    }
}

/// The whole answer, read by main while a sibling sends the question.
fn exchange(handle: i64) -> bool {
    let worker = Worker::start(sends, handle as u64);
    let mut answer = [0u8; 1024];
    let (mut total, mut polls) = (0, 0);
    let deadline = sys::time() + OP_MS;
    let whole = loop {
        let got = &answer[..total];
        if contains(got, STATUS) && contains(got, REPLY) {
            break true;
        }
        if total == answer.len() || polls == MAX_POLLS || sys::time() >= deadline {
            break false;
        }
        match sys::sock_recv(handle, &mut answer[total..]) {
            n if n > 0 => total += n as usize,
            sys::EAGAIN => {
                polls += 1;
                let _ = sys::yield_now();
            }
            _ => break false,
        }
    };
    worker.join() == REQUEST.len() as i64 && whole
}

/// The server takes one connection at a time and starts again after each, so one
/// may come between two of them. It takes five in all: `net_proof` up to three.
fn prove_a_connection() {
    let mut done = false;
    for _ in 0..2 {
        let handle = sys::sock_connect(&PEER, PEER_PORT);
        if handle <= 0 {
            continue;
        }
        done = exchange(handle);
        expect(sys::sock_close(handle) == 0, b"shared connection close");
        expect(
            sys::sock_send(handle, REQUEST) == sys::EINVAL,
            b"a closed connection sent",
        );
        if done {
            break;
        }
    }
    expect(done, b"two threads on one connection");
}
