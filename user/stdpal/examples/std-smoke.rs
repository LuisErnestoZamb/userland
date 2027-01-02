//! Ring-3 end-to-end consumer for the patched `std` (issue #17).
//!
//! The link gate (issue #11) already proves this fixture *links* into a
//! rooted image; the `smoke-user` std step boots it in QEMU and observes
//! each proof on the serial line, in order:
//!
//! 1. `STD_LINKED_FORMAT_OK` — `format!`/`String`/`fmt::Write`;
//! 2. `STD_LINKED_ALLOC_OK` — `Vec`/`String`/`HashMap` growth through the
//!    arena-backed `GlobalAlloc` (patch `0011`) and the free path;
//! 3. `STD_LINKED_FS_OK` — `std::fs` over the kernel volume (patch `0010`):
//!    write, seek, truncate, rename, list and remove, byte-exact, then
//!    `create_dir`, `create_new` and `remove_dir` (patch `0013`), with the kind
//!    of each refusal;
//! 4. `STD_LINKED_THREAD_OK` — `std::thread::spawn`/`join` with issue #2's
//!    per-thread key values: the child starts on its own zeroed table
//!    (reads `0`, not main's `0xA`), writes `0xB`, and main's value
//!    survives the child's exit — the exact condition that used to abort
//!    `spawn` inside `ThreadInit::init`;
//! 5. `STD_LINKED_TIME_OK` — `Instant` advances across `thread::sleep` and
//!    `SystemTime` is after 2001, with the argument count `std::env::args`
//!    reports (patch `0009`; a boot module has none);
//! 6. `STD_ALLOC_ARENA_OK` — more live blocks than the kernel gives mappings,
//!    and alloc/free cycles that add up to more than the address window: both
//!    fail with one mapping per allocation. Then `STD_ALLOC_PIECES_OK`: 4096
//!    small blocks, 128 large ones and 64 aligned mappings at one time, and
//!    hundreds of mappings released in another order (reemplazo issue #94);
//! 7. `STD_STDERR_OK` — the marker itself is written through `io::stderr`,
//!    and nowhere else, so its arrival is the proof;
//! 8. `STD_HASHMAP_OK` — a `HashMap` with every key and value checked, seeded
//!    by `random_bytes` (45), which is also read directly;
//! 9. `STD_STDIN_WAITING`, then `STD_STDIN_OK` — the lane types `42` and Enter
//!    when it sees the first one, and `io::stdin` must read exactly that;
//! 10. `STD_ARGS_OK` — this program starts itself again (`spawn_path`, 61) with
//!     arguments; the second process compares what `std::env::args` gives it
//!     and reports through its exit status;
//! 11. `STD_SYNC_OK` — `Mutex`, `Condvar`, `RwLock`, `Once`, `OnceLock` and
//!     `mpsc` between threads (futex, 56 and 57), the upper limit of
//!     `recv_timeout` (patch `0014`), a thread with a name and a stack size of
//!     its own, the destructor of a child's `thread_local!`, and threads that
//!     nobody joins, also those of `thread::scope` (patch `0015`). Last, this
//!     program starts itself again to overflow a thread's stack: the kernel must
//!     end that process at the guard below the stack (patch `0016`), so the
//!     serial port shows a `USER_FAULT` here. Then `STD_BARRIER_OK`: nobody leaves
//!     a `Barrier` before the last thread comes, then all do, with one leader;
//! 12. `STD_RT_OK` — a program with an ordinary `fn main` (`std-rt.rs`) starts
//!     through `lang_start` (patch `0017`): the exit status is what `main`
//!     returned, 1 after an error or a panic, and a thread that sleeps does not
//!     keep the process. That program prints the marker, without a line end, so
//!     it only arrives if the runtime flushes stdout after `main`;
//! 13. `STD_PROCESS_OK` — `std::process::Command` (patch `0018`) over the same
//!     program: `status`, `spawn`, `try_wait`, `wait` and `kill`. A killed child
//!     did not succeed, a status is 0 to 255, and what is not supported is an
//!     error: a variable for the child, and this program's own `Stdout` as its stderr;
//! 14. `STD_PIPE_OK` — `std::io::pipe` (patch `0019`) between threads: more bytes
//!     than the kernel keeps, in order, a read that waits for a late writer, the
//!     end after the last writer, `BrokenPipe` without a reader, and 40 pipes
//!     open at once, twice;
//! 15. `STD_PIPE_FULL_OK` — `std-rt` with a pipe as its stdout (system call 94)
//!     prints more than the pipe holds while nobody reads: `println!` waits
//!     (patch `0020`), then every line arrives in order, and the child ends with
//!     the status 0;
//! 16. `STD_OUTPUT_OK` — `Command::output` (patch `0021`) of `std-rt`, which
//!     prints more than a pipe holds to stderr and then to stdout: every line of
//!     both arrives, with the status 0. Also an input that is null or a pipe,
//!     streams that are null, and a `println!` that nobody can read any more: it
//!     panics with the message of `BrokenPipe`;
//!
//!     Then `STD_EXISTING_PIPE_OK` and `STD_FILE_STDIO_OK`: a pipe and a file that
//!     this program has open as a child's stream (patches `0026` and `0029`). Then
//!     `STD_FULL_FILE_OK`: a write into a file that can hold no more is
//!     `StorageFull` (patch `0030`), also for a child that prints into it, whose
//!     `println!` panics with that message. Then `STD_FULL_OPEN_OK`: so is a new
//!     file or directory when the volume has no place for one more;
//!
//!     Then four things that `std` keeps in this process. `STD_PATHS_OK`: the
//!     current directory, relative paths, `canonicalize`, `metadata("/")` and
//!     `remove_dir_all` (patches `0032` and `0033`). `STD_ENV_OK`: variables, lists
//!     of paths, `temp_dir`, `home_dir`, and a child that begins with none of them
//!     and in `/` (`0032` and `0035`). `STD_CLONE_OK`: `try_clone` of a file, which
//!     has one position, and of both ends of a pipe, which ends with the last clone
//!     (`0034`). `STD_STDIN_LONG_OK`: a child reads its stdin with a buffer over the
//!     64 KiB that the kernel takes (`0035`);
//! 17. `STD_ARGS_MANY_OK` — `std-rt` gets as many bytes of arguments as the
//!     kernel takes, in hundreds of them and a large one, and finds them all with
//!     `std::env::args` (patch `0022`). One byte more is `ArgumentListTooLong`
//!     and starts nothing;
//! 18. `STD_LINKED_EXIT_OK` — every check passed, so the exit status is 0
//!     and the process leaves through std's real exit path (patch `0008`'s
//!     TLS-destructor walk, then kernel exit syscall 1), which the kernel
//!     answers with `USER_RETURN_OK`.
//!
//! Any failed check prints `STD_SMOKE_FAIL: <case>` and exits 1 — the
//! lane treats that line as fatal, so a wrong-but-loud run can never be
//! mistaken for a pass.
#![feature(random, restricted_std)]
#![no_main]

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::env;
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::hint::black_box;
use std::io::{self, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::random::{Rng as _, SystemRng};
use std::string::String;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Barrier, Condvar, LockResult, Mutex, Once, OnceLock, RwLock, TryLockError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};
use std::vec::Vec;

// One process-global key identity whose *values* live in each thread's
// own table at the kernel-published FS base (issue #2, option (a)).
thread_local! {
    static IDENT: Cell<u64> = const { Cell::new(0) };
}

/// Write, seek, truncate, rename, list and remove one file. Returns the
/// number of bytes of the payload that came back.
fn fs_round_trip() -> io::Result<usize> {
    const PAYLOAD: &[u8] = b"std-smoke fs round-trip 42";
    let mut file = File::create("/STDLINK.TXT")?;
    file.write_all(PAYLOAD)?;
    drop(file);
    must(fs::read("/STDLINK.TXT")? == PAYLOAD, "fs read back");
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .open("/STDLINK.TXT")?;
    file.seek(SeekFrom::Start(10))?;
    let mut word = [0; 2];
    file.read_exact(&mut word)?;
    must(&word == b"fs", "fs seek");
    file.set_len(9)?;
    must(file.metadata()?.len() == 9, "fs truncate");
    drop(file);
    fs::rename("/STDLINK.TXT", "/STDLINK2.TXT")?;
    let mut listed = false;
    for entry in fs::read_dir("/")? {
        listed |= entry?.file_name() == "STDLINK2.TXT";
    }
    must(listed, "fs directory listing");
    // A missing file is NotFound (ENOENT from the kernel), not InvalidInput.
    let missing = File::open("/STDMISS.TXT");
    must(
        matches!(&missing, Err(e) if e.kind() == io::ErrorKind::NotFound),
        "fs missing file is not NotFound",
    );
    fs::remove_file("/STDLINK2.TXT")?;
    must(
        fs::read("/STDLINK2.TXT").is_err(),
        "fs removed file stays removed",
    );
    directories()?;
    Ok(PAYLOAD.len())
}

/// Make a directory and a new file in it, and remove both. Each refusal has the
/// kind that upstream gives it.
fn directories() -> io::Result<()> {
    let refused = |result: io::Result<()>, kind: io::ErrorKind, case: &str| {
        must(matches!(result, Err(e) if e.kind() == kind), case);
    };
    let create_new = || File::create_new("/STDDIR/NEW.TXT");
    fs::create_dir("/STDDIR")?;
    must(fs::metadata("/STDDIR")?.is_dir(), "fs new directory");
    let again = fs::create_dir("/STDDIR");
    refused(
        again,
        io::ErrorKind::AlreadyExists,
        "fs directory made twice",
    );
    create_new()?.write_all(b"new")?;
    let again = create_new().map(drop);
    refused(
        again,
        io::ErrorKind::AlreadyExists,
        "fs create_new of a file",
    );
    must(
        fs::read("/STDDIR/NEW.TXT")? == b"new",
        "fs create_new kept it",
    );
    let full = fs::remove_dir("/STDDIR");
    refused(full, io::ErrorKind::DirectoryNotEmpty, "fs full directory");
    fs::remove_file("/STDDIR/NEW.TXT")?;
    fs::remove_dir("/STDDIR")?;
    let gone = fs::remove_dir("/STDDIR");
    refused(gone, io::ErrorKind::NotFound, "fs removed directory");
    Ok(())
}

/// The address window of a process (`mmpolicy`).
/// `alloc-harness/run.py` fails when it is not the kernel's.
const WINDOW_MIB: usize = 1022;

const LIVE_BLOCKS: usize = 64;

/// The largest block that the allocator serves from its arena (`ARENA_MAX` in
/// patch `0011`), so the window is crossed in the fewest cycles.
const CYCLE_LEN: usize = 96 * 1024;
/// One more than fit in the window: if each cycle spent new addresses, the last
/// one would be refused.
const CYCLES: usize = (WINDOW_MIB << 20) / CYCLE_LEN + 1;
const _: () = assert!(CYCLES * CYCLE_LEN > WINDOW_MIB << 20);
const MAPPED_CYCLES: usize = 76;

/// A block of `len` bytes, all `fill`. A refused allocation is a failed case.
fn block(len: usize, fill: u8) -> Vec<u8> {
    let mut bytes = Vec::new();
    if bytes.try_reserve_exact(len).is_err() {
        fail("arena allocation refused");
    }
    bytes.resize(len, fill);
    // Without this the compiler may remove an allocation nobody looks at.
    black_box(bytes)
}

fn holds(bytes: &[u8], len: usize, fill: u8) -> bool {
    bytes.len() == len && bytes.iter().all(|&byte| byte == fill)
}

fn arena() {
    let len = |index: usize| 24 + index * 8;
    let mut live: Vec<Option<Vec<u8>>> = (0..LIVE_BLOCKS)
        .map(|index| Some(block(len(index), index as u8)))
        .collect();
    let intact = |live: &[Option<Vec<u8>>]| {
        live.iter().enumerate().all(|(index, bytes)| {
            bytes
                .as_ref()
                .is_none_or(|bytes| holds(bytes, len(index), index as u8))
        })
    };
    must(intact(&live), "arena live blocks");
    // Holes between live blocks, used again: no neighbour may change.
    for slot in live.iter_mut().step_by(2) {
        *slot = None;
    }
    must(intact(&live), "arena blocks beside freed ones");
    for index in (0..LIVE_BLOCKS).step_by(2) {
        live[index] = Some(block(len(index), index as u8));
    }
    must(
        live.iter().all(Option::is_some) && intact(&live),
        "arena blocks in used holes",
    );

    const SIZES: [usize; 4] = [16, 500, 4096, 20_000];
    for fill in 0..=u8::MAX {
        let len = SIZES[usize::from(fill) % SIZES.len()];
        must(holds(&block(len, fill), len, fill), "arena cycle contents");
    }
    for _ in 0..CYCLES {
        let mut bytes = Vec::new();
        if bytes.try_reserve_exact(CYCLE_LEN).is_err() {
            fail("arena spent the address window");
        }
        // One byte is enough: filling them all would write 1 GiB.
        bytes.push(1_u8);
        black_box(&mut bytes);
    }
    must(intact(&live), "arena live blocks after the cycles");

    // Above that size each block is a mapping, and what the kernel took back it
    // gives out again: nothing else is mapped meanwhile.
    let place = || {
        let bytes = block(CYCLE_LEN + 1, 0x5A);
        bytes.as_ptr().addr()
    };
    let first = place();
    must(
        (0..MAPPED_CYCLES).all(|_| place() == first),
        "arena mapped block in a new place",
    );
}

/// A 4 MiB program of small boxes: 128 chunks of the arena, each one a mapping.
const BOXES: usize = 4096;
/// Blocks above `ARENA_MAX`, so each one is a mapping.
const LARGE_LEN: usize = 128 * 1024;
const LARGE_BLOCKS: usize = 128;
/// Mappings from `mem_map_aligned`.
const ALIGNED: usize = 64;
const ALIGN: usize = 64 * 1024;

/// How many of `count` pieces of `len` bytes there can be at one time. Each has
/// its own contents, which are looked at when all of them are there.
fn pieces_at_once(case: &str, count: usize, len: usize) -> usize {
    let mut live: Vec<Vec<u8>> = Vec::with_capacity(count);
    for index in 0..count {
        let mut piece = Vec::new();
        if piece.try_reserve_exact(len).is_err() {
            break;
        }
        piece.resize(len, index as u8);
        live.push(black_box(piece));
    }
    must(
        live.iter()
            .enumerate()
            .all(|(index, piece)| holds(piece, len, index as u8)),
        case,
    );
    live.len()
}

/// The same for mappings with an alignment above a page, which `std` never asks
/// for.
fn aligned_at_once() -> usize {
    let mut live = Vec::with_capacity(ALIGNED);
    for _ in 0..ALIGNED {
        // SAFETY: no argument is an address.
        let base = unsafe { syscall(NR_MEM_MAP_ALIGNED, [PAGE as u64, ALIGN as u64, 0]) };
        if base <= 0 {
            must(base == ENOMEM, "aligned mapping refused");
            break;
        }
        must((base as usize).is_multiple_of(ALIGN), "aligned mapping");
        live.push(base as u64);
    }
    for &base in &live {
        unmap(base, PAGE);
    }
    live.len()
}

fn map(len: usize) -> u64 {
    // SAFETY: no argument is an address.
    let base = unsafe { syscall(NR_MMAP, [len as u64, 0]) };
    if base <= 0 {
        fail(&format!("mapping refused: {base}"));
    }
    base as u64
}

fn unmap(base: u64, len: usize) {
    // SAFETY: a mapping of `map` or `mem_map_aligned` that nothing refers to.
    let result = unsafe { syscall(NR_MUNMAP, [base, len as u64]) };
    must(result == 0, "munmap of a live mapping");
}

const MAPPINGS: usize = 600;

/// Many mappings released in another order than they were made: neighbours of the
/// same length, which the kernel keeps together, and of two lengths, which it
/// cannot. What is left keeps its contents, and all the addresses come back.
fn mappings_in_any_order(len: impl Fn(usize) -> usize) {
    let live: Vec<u64> = (0..MAPPINGS).map(|index| map(len(index))).collect();
    // SAFETY: each one is a live mapping of at least 8 bytes, aligned to a page.
    let word =
        |base: u64| unsafe { &mut *std::ptr::with_exposed_provenance_mut::<u64>(base as usize) };
    for &base in &live {
        *word(base) = base;
    }
    for part in [1, 0, 2] {
        for (index, &base) in live.iter().enumerate() {
            if index % 3 == part {
                must(*word(base) == base, "mapping changed by another one");
                unmap(base, len(index));
            }
        }
    }
    let first = map(len(0));
    must(first == live[0], "released addresses not used again");
    unmap(first, len(0));
}

/// The kernel keeps no more than the memory allows, but it keeps all of that
/// (reemplazo issue #94). Returns the numbers for the marker.
fn many_pieces() -> String {
    let boxes = pieces_at_once("small pieces changed", BOXES, 1024);
    let large = pieces_at_once("large pieces changed", LARGE_BLOCKS, LARGE_LEN);
    let aligned = aligned_at_once();
    let report =
        format!("boxes={boxes}/{BOXES} large={large}/{LARGE_BLOCKS} aligned={aligned}/{ALIGNED}");
    if (boxes, large, aligned) != (BOXES, LARGE_BLOCKS, ALIGNED) {
        fail(&format!("pieces at once: {report}"));
    }
    mappings_in_any_order(|_| PAGE);
    mappings_in_any_order(|index| (1 + index % 2) * PAGE);
    report
}

const MAP_ENTRIES: u64 = 200;

fn hash_map() {
    let key = |index: u64| format!("key-{index}");
    let value = |index: u64| index * index + 7;
    let mut map = HashMap::new();
    for index in 0..MAP_ENTRIES {
        must(
            map.insert(key(index), value(index)).is_none(),
            "map key was already there",
        );
    }
    must(map.len() as u64 == MAP_ENTRIES, "map length");
    must(
        (0..MAP_ENTRIES).all(|index| map.get(&key(index)) == Some(&value(index))),
        "map values",
    );
    must(!map.contains_key("key-absent"), "map absent key");
    for index in (0..MAP_ENTRIES).step_by(2) {
        must(
            map.remove(&key(index)) == Some(value(index)),
            "map removed value",
        );
    }
    must(
        (0..MAP_ENTRIES)
            .all(|index| map.get(&key(index)).copied() == (index % 2 == 1).then(|| value(index))),
        "map after removals",
    );

    // The source of the map's seeds: two equal or empty answers of 32 bytes
    // do not happen by chance.
    let (mut first, mut second) = ([0u8; 32], [0u8; 32]);
    SystemRng.fill_bytes(&mut first);
    SystemRng.fill_bytes(&mut second);
    must(first != [0; 32] && second != [0; 32], "random bytes empty");
    must(first != second, "random bytes repeat");
}

/// How long the lane, or the second process, may take to answer.
const ANSWER_LIMIT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(10);

/// What the lane types (`SMOKE_USER_STD_KEYS` in `xtask/src/lane_user.rs`). The
/// kernel hands over a finished line without its line feed.
const TYPED: &str = "42";

fn typed_line() -> String {
    let start = Instant::now();
    let mut line = String::new();
    // The console does not wait: until a line is finished it reads as the end.
    while line.is_empty() {
        if let Err(e) = io::stdin().read_line(&mut line) {
            fail(&format!("stdin read: {e}"));
        }
        must(start.elapsed() < ANSWER_LIMIT, "stdin got no line");
        std::thread::sleep(POLL);
    }
    line
}

const NR_OPEN: u64 = 10;
const NR_CLOSE: u64 = 11;
const NR_READ: u64 = 12;
const NR_WRITE: u64 = 13;
const NR_WAITPID: u64 = 23;
const NR_MMAP: u64 = 31;
const NR_MUNMAP: u64 = 32;
const NR_SEEK: u64 = 46;
const NR_MEM_MAP_ALIGNED: u64 = 51;
const NR_FUTEX_WAKE: u64 = 57;
const NR_PIPE_CREATE: u64 = 60;
const NR_SPAWN_PATH: u64 = 61;
const NR_SPAWN_STDIO: u64 = 94;
const EFAULT: i64 = -2;
const EAGAIN: i64 = -11;
const ENOMEM: i64 = -12;
const EBUSY: i64 = -16;

/// The kernel's name for the boot module `init`, which is this program.
const SELF_IMAGE: &str = "/INIT.ELF";
/// The kernel's name for the boot module `hello`, which is `std-rt` here.
const RT_IMAGE: &str = "/CHILD.ELF";
const ARGUMENTS: [&str; 3] = ["std-smoke", "--value", "forty two"];
/// Neither success nor what `fail` gives, so only the comparison yields it.
const ARGUMENTS_MATCH: i32 = 7;

/// A raw call, for what `std` does not offer: a process whose first argument is
/// not its own name, one with a pipe as a stream, and the kernel's answer about
/// an address.
///
/// # Safety
///
/// `nr` is a system call that takes these arguments; an address among them is
/// followed by the length of a buffer that is live for the whole call.
unsafe fn syscall<const N: usize>(nr: u64, args: [u64; N]) -> i64 {
    const { assert!(N <= 6) };
    let mut all = [0; 6];
    all[..N].copy_from_slice(&args);
    let args = all;
    let result;
    // SAFETY: the gate takes the number in rax and the arguments in these
    // registers, changes only rax, and runs on the kernel's stack. The caller
    // answers for the buffers.
    unsafe {
        core::arch::asm!(
            "int 0x80",
            inlateout("rax") nr as i64 => result,
            in("rdi") args[0],
            in("rsi") args[1],
            in("rdx") args[2],
            in("r10") args[3],
            in("r8") args[4],
            in("r9") args[5],
            options(nostack),
        );
    }
    result
}

/// Start this program again with `arguments` and return its exit status.
fn run_self(arguments: &[&str]) -> i64 {
    run(SELF_IMAGE, arguments)
}

/// The arguments as the kernel takes them, each with a zero after it.
fn argument_block(arguments: &[&str]) -> Vec<u8> {
    let mut argv = Vec::new();
    for argument in arguments {
        argv.extend_from_slice(argument.as_bytes());
        argv.push(0);
    }
    argv
}

/// Start the program `image` with `arguments` and return its exit status.
fn run(image: &str, arguments: &[&str]) -> i64 {
    let argv = argument_block(arguments);
    // SAFETY: `spawn_path` reads the path and the argument block, two live
    // buffers passed with their exact lengths.
    let pid = unsafe {
        syscall(
            NR_SPAWN_PATH,
            [
                image.as_ptr() as u64,
                image.len() as u64,
                argv.as_ptr() as u64,
                argv.len() as u64,
            ],
        )
    };
    if pid <= 0 {
        fail(&format!("{} spawn: {pid}", arguments[0]));
    }
    exit_status(arguments[0], pid)
}

/// The exit status of the child `pid`, or `EBUSY` while it runs.
fn try_exit_status(pid: i64) -> i64 {
    // SAFETY: `waitpid` takes a pid and options, and no address.
    unsafe { syscall(NR_WAITPID, [pid as u64, 0]) }
}

/// Wait for the child `pid`, with a limit.
fn exit_status(case: &str, pid: i64) -> i64 {
    let start = Instant::now();
    loop {
        let status = try_exit_status(pid);
        if status != EBUSY {
            return status;
        }
        if start.elapsed() >= ANSWER_LIMIT {
            fail(&format!("{case} process did not end"));
        }
        std::thread::sleep(POLL);
    }
}

/// Half the default: the children need little.
const CHILD_STACK: usize = 32 * 1024;

fn child<T: Send + 'static>(case: &str, run: impl FnOnce() -> T + Send + 'static) -> JoinHandle<T> {
    thread::Builder::new()
        .stack_size(CHILD_STACK)
        .spawn(run)
        .unwrap_or_else(|e| fail(&format!("{case}: spawn: {e}")))
}

/// Join with a limit, so that a lost wake-up fails with the name of its case.
fn finish<T>(case: &str, handle: JoinHandle<T>) -> T {
    let start = Instant::now();
    while !handle.is_finished() {
        if start.elapsed() >= ANSWER_LIMIT {
            fail(&format!("{case}: a child did not end"));
        }
        thread::sleep(POLL);
    }
    handle
        .join()
        .unwrap_or_else(|_| fail(&format!("{case}: join")))
}

fn locked<G>(result: LockResult<G>) -> G {
    result.unwrap_or_else(|_| fail("sync poisoned lock"))
}

/// At once, beside main. The kernel had room for three (issue #66).
const CHILDREN: u32 = 8;
const INCREMENTS: u32 = 500;

fn mutex() {
    static COUNTER: Mutex<u32> = Mutex::new(0);
    // Held while the children start, so that each of them has to wait for it.
    let held = locked(COUNTER.lock());
    let children = [(); CHILDREN as usize].map(|()| {
        child("mutex", || {
            for round in 0..INCREMENTS {
                let mut counter = locked(COUNTER.lock());
                let before = *counter;
                // Let the others run between the read and the write: without
                // exclusion they would lose increments.
                if round % 8 == 0 {
                    thread::yield_now();
                }
                *counter = before + 1;
            }
        })
    });
    thread::sleep(POLL);
    must(*held == 0, "mutex did not exclude the children");
    drop(held);
    for handle in children {
        finish("mutex", handle);
    }
    must(
        *locked(COUNTER.lock()) == CHILDREN * INCREMENTS,
        "mutex total",
    );
}

struct Gate {
    waiting: bool,
    open: bool,
}

fn condvar() {
    static GATE: Mutex<Gate> = Mutex::new(Gate {
        waiting: false,
        open: false,
    });
    static OPENED: Condvar = Condvar::new();
    let waiter = child("condvar", || {
        let mut gate = locked(GATE.lock());
        gate.waiting = true;
        let mut wakes = 0;
        while !gate.open {
            gate = locked(OPENED.wait(gate));
            wakes += 1;
        }
        wakes
    });
    // `waiting` can only be seen here once `wait` has released the mutex.
    let start = Instant::now();
    while !locked(GATE.lock()).waiting {
        must(start.elapsed() < ANSWER_LIMIT, "condvar child never waited");
        thread::sleep(POLL);
    }
    thread::sleep(POLL);
    must(!waiter.is_finished(), "condvar did not wait");
    locked(GATE.lock()).open = true;
    OPENED.notify_one();
    let wakes = finish("condvar", waiter);
    must(wakes >= 1, "condvar predicate was true without a wait");
}

const WRITES: u32 = 200;

fn rwlock() {
    /// The second number is always twice the first, except inside a write.
    static PAIR: RwLock<(u32, u32)> = RwLock::new((0, 0));
    let held = locked(PAIR.read());
    // It ends only if two readers can hold the lock at once.
    let reader = child("rwlock second reader", || *locked(PAIR.read()));
    must(
        finish("rwlock second reader", reader) == (0, 0),
        "rwlock first value",
    );
    must(
        matches!(PAIR.try_write(), Err(TryLockError::WouldBlock)),
        "rwlock writer beside a reader",
    );

    let writer = child("rwlock writer", || {
        for _ in 0..WRITES {
            let mut pair = locked(PAIR.write());
            pair.0 += 1;
            thread::yield_now();
            pair.1 = pair.0 * 2;
        }
    });
    let readers = [(); 2].map(|()| {
        child("rwlock readers", || {
            (0..WRITES).all(|_| {
                let pair = locked(PAIR.read());
                let first = pair.0;
                thread::yield_now();
                *pair == (first, first * 2)
            })
        })
    });
    thread::sleep(POLL);
    must(*held == (0, 0), "rwlock did not exclude the writer");
    drop(held);
    finish("rwlock writer", writer);
    for reader in readers {
        must(finish("rwlock readers", reader), "rwlock torn value");
    }
    must(
        *locked(PAIR.read()) == (WRITES, WRITES * 2),
        "rwlock last value",
    );
}

/// How long an initialization takes, so that the other thread arrives during it.
const INIT_TIME: Duration = Duration::from_millis(50);

fn once() {
    static ONCE: Once = Once::new();
    static RUNS: AtomicU32 = AtomicU32::new(0);
    static DONE: AtomicBool = AtomicBool::new(false);
    let callers = [(); 2].map(|()| {
        child("once", || {
            ONCE.call_once(|| {
                RUNS.fetch_add(1, Ordering::Relaxed);
                thread::sleep(INIT_TIME);
                DONE.store(true, Ordering::Relaxed);
            });
            DONE.load(Ordering::Relaxed)
        })
    });
    for caller in callers {
        must(finish("once", caller), "once returned before the end");
    }
    must(RUNS.load(Ordering::Relaxed) == 1, "once runs");

    static CELL: OnceLock<u32> = OnceLock::new();
    static INITS: AtomicU32 = AtomicU32::new(0);
    let callers = [10, 20].map(|own| {
        child("once lock", move || {
            *CELL.get_or_init(|| {
                INITS.fetch_add(1, Ordering::Relaxed);
                thread::sleep(INIT_TIME);
                own
            })
        })
    });
    let [first, second] = callers.map(|caller| finish("once lock", caller));
    must(
        first == second && CELL.get() == Some(&first),
        "once lock value",
    );
    must(INITS.load(Ordering::Relaxed) == 1, "once lock runs");
}

/// The threads of each round, and the rounds of the one `Barrier`.
const WAITERS: u32 = 4;
const ROUNDS: u32 = 3;

/// Nobody leaves `wait` before the last one comes. Then all do, once each, and one
/// of them is the leader.
fn barrier() {
    static BARRIER: Barrier = Barrier::new(WAITERS as usize);
    static CAME: AtomicU32 = AtomicU32::new(0);
    static LEFT: AtomicU32 = AtomicU32::new(0);
    let waiter = || {
        child("barrier", || {
            CAME.fetch_add(1, Ordering::SeqCst);
            let is_leader = BARRIER.wait().is_leader();
            LEFT.fetch_add(1, Ordering::SeqCst);
            is_leader
        })
    };
    for round in 0..ROUNDS {
        let left_before = round * WAITERS;
        let mut waiters: Vec<_> = (1..WAITERS).map(|_| waiter()).collect();
        let start = Instant::now();
        while CAME.load(Ordering::SeqCst) != left_before + WAITERS - 1 {
            must(
                start.elapsed() < ANSWER_LIMIT,
                "barrier: a child never came",
            );
            thread::sleep(POLL);
        }
        // Time for one that does not wait to leave.
        thread::sleep(POLL);
        must(
            LEFT.load(Ordering::SeqCst) == left_before,
            "barrier did not wait for the last one",
        );
        waiters.push(waiter());
        let leaders = waiters
            .into_iter()
            .map(|handle| finish("barrier", handle))
            .filter(|is_leader| *is_leader)
            .count();
        must(leaders == 1, "barrier leaders");
        must(
            LEFT.load(Ordering::SeqCst) == left_before + WAITERS,
            "barrier: not all left once",
        );
    }
}

const MESSAGES: u32 = 100;

fn channel() {
    let (sender, receiver) = mpsc::channel();
    let producer = child("mpsc", move || {
        (0..MESSAGES).all(|message| {
            // The receiver finds the channel empty, and parks, more than once.
            if message % 25 == 0 {
                thread::sleep(POLL);
            }
            sender.send(message).is_ok()
        })
    });
    // The iterator ends when the child drops the sender.
    must(receiver.iter().eq(0..MESSAGES), "mpsc messages");
    must(finish("mpsc", producer), "mpsc send");
}

const RECV_TIMEOUT: Duration = Duration::from_millis(100);
/// Generous for a slow machine, and still far under the time since the start
/// that an absolute deadline (before patch `0014`) added to the wait.
const RECV_LIMIT: Duration = Duration::from_secs(2);

fn channel_timeout() {
    // The sender stays alive: without it the answer would be `Disconnected`.
    let (_sender, receiver) = mpsc::channel::<u32>();
    let start = Instant::now();
    let answer = receiver.recv_timeout(RECV_TIMEOUT);
    let waited = start.elapsed();
    must(
        answer == Err(RecvTimeoutError::Timeout),
        "recv_timeout answer",
    );
    if waited < RECV_TIMEOUT || waited >= RECV_LIMIT {
        fail(&format!("recv_timeout waited {waited:?}"));
    }
}

const THREAD_NAME: &str = "std-worker";
const BIG_STACK: usize = 80 * 1024;
/// More than the whole default stack (64 KiB): if `stack_size` were ignored,
/// this would meet the guard and end the process.
const BIG_LOCAL: usize = 68 * 1024;

fn named_thread() {
    let worker = thread::Builder::new()
        .name(THREAD_NAME.into())
        .stack_size(BIG_STACK)
        .spawn(|| {
            let mut local = [0x5A_u8; BIG_LOCAL];
            let intact = holds(black_box(&mut local), BIG_LOCAL, 0x5A);
            intact && thread::current().name() == Some(THREAD_NAME)
        })
        .unwrap_or_else(|e| fail(&format!("named thread: spawn: {e}")));
    must(
        worker.thread().name() == Some(THREAD_NAME),
        "named thread handle",
    );
    must(finish("named thread", worker), "named thread");
}

static DROPS: AtomicU32 = AtomicU32::new(0);

struct CountsDrop;

impl Drop for CountsDrop {
    fn drop(&mut self) {
        DROPS.fetch_add(1, Ordering::Relaxed);
    }
}

thread_local! {
    static COUNTS_DROP: CountsDrop = const { CountsDrop };
}

fn tls_destructor() {
    let worker = child("tls destructor", || {
        COUNTS_DROP.with(|_| ());
        DROPS.load(Ordering::Relaxed)
    });
    must(
        finish("tls destructor", worker) == 0,
        "tls destructor ran too early",
    );
    must(DROPS.load(Ordering::Relaxed) == 1, "tls destructor runs");
}

/// Each stack is a mapping. One that is released is used again, so these many
/// threads have few places for theirs, and with a leak each has its own. They do not cross the address window: that would take over 25,000
/// threads. `thread-harness` does it with a smaller one.
const DETACHED: usize = 256;

fn detached_threads() {
    let (sender, receiver) = mpsc::channel();
    let mut stacks = BTreeSet::new();
    for index in 0..DETACHED {
        let sender = sender.clone();
        let handle = child("detached", move || {
            let on_stack = 0_u8;
            let page = black_box(&raw const on_stack).addr() / 4096;
            sender.send((index, page)).is_ok()
        });
        // Some end before their handle is dropped, the others after it.
        let start = Instant::now();
        while index % 16 == 0 && !handle.is_finished() {
            must(start.elapsed() < ANSWER_LIMIT, "detached child did not end");
            thread::sleep(POLL);
        }
        drop(handle);
        let Ok((ran, page)) = receiver.recv_timeout(ANSWER_LIMIT) else {
            fail("detached child did not run");
        };
        must(ran == index, "detached child did not run");
        stacks.insert(page);
    }
    must(
        stacks.len() < DETACHED / 2,
        "detached stacks were not released",
    );
}

const SCOPES: u32 = 20;

fn scopes_without_join() {
    for _ in 0..SCOPES {
        let ended = AtomicU32::new(0);
        thread::scope(|scope| {
            for _ in 0..CHILDREN {
                thread::Builder::new()
                    .stack_size(CHILD_STACK)
                    .spawn_scoped(scope, || ended.fetch_add(1, Ordering::Relaxed))
                    .unwrap_or_else(|e| fail(&format!("scope: spawn: {e}")));
            }
        });
        must(
            ended.load(Ordering::Relaxed) == CHILDREN,
            "scope ended before its threads",
        );
    }
}

/// What the second process is told to do.
const OVERFLOW: [&str; 1] = ["stack-overflow"];
const MAIN_OVERFLOW: [&str; 1] = ["main-stack-overflow"];
/// `MIN` and `MAX` in `mmpolicy/src/stack.rs`.
const MIN_MAIN_STACK: usize = 64 * 1024;
const MAX_MAIN_STACK: usize = 8 * 1024 * 1024;
/// Its exit status when the overflow did not end it.
const SURVIVED: i32 = 8;
/// What the kernel gives a process that it ends for a fault. `fail` gives the
/// same, but it prints the line that fails the lane.
const FAULTED: i64 = 1;
const PAGE: usize = 4096;

/// Is the page at `page` mapped? Asked of the kernel, without touching it.
fn is_mapped(page: usize) -> bool {
    // SAFETY: the kernel checks the address and only compares it with those that
    // threads wait at. Nobody waits at one of these.
    let result = unsafe { syscall(NR_FUTEX_WAKE, [page as u64, 1, 0, 0]) };
    must(result == 0 || result == EFAULT, "overflow: futex_wake");
    result == 0
}

/// Use the stack down to `limit`, a frame of about 1 KiB at a time.
#[inline(never)]
fn descend(limit: usize) -> usize {
    let mut frame = black_box([1_u8; 1024]);
    let here = (&raw const frame).addr();
    let below = if here > limit { descend(limit) } else { 0 };
    // Used after the call, so that no frame can be given up before it.
    below + usize::from(black_box(&mut frame)[0])
}

/// The second process: overflow a stack that has the memory of another thread
/// below its guard. Without the guard that would be written over in silence.
fn overflow_a_stack() -> ! {
    let _below = child("overflow neighbour", || thread::sleep(ANSWER_LIMIT));
    let overflows = child("overflow", || {
        let local = black_box(0_u8);
        let page = (&raw const local).addr() & !(PAGE - 1);
        let guard = (0..=CHILD_STACK / PAGE)
            .map(|pages| page - pages * PAGE)
            .find(|&page| !is_mapped(page))
            .unwrap_or_else(|| fail("overflow: no guard below the stack"));
        // The middle of the guard: the neighbour's memory starts below it.
        descend(guard + PAGE / 2)
    });
    let _ = overflows.join();
    std::process::exit(SURVIVED)
}

/// The same for the stack that the kernel gave the process (issue #95): it has at
/// least 64 KiB, all of it can be used, and the page below it is not mapped.
fn overflow_the_main_stack() -> ! {
    let local = black_box(0_u8);
    let page = (&raw const local).addr() & !(PAGE - 1);
    let pages = |up: bool| {
        (1..=MAX_MAIN_STACK / PAGE)
            .map(|pages| match up {
                true => page + pages * PAGE,
                false => page - pages * PAGE,
            })
            .take_while(|&page| is_mapped(page))
            .count()
    };
    let below = pages(false);
    let size = (pages(true) + 1 + below) * PAGE;
    if !(MIN_MAIN_STACK..=MAX_MAIN_STACK).contains(&size) {
        fail(&format!("overflow: a main stack of {size} bytes"));
    }
    let base = page - below * PAGE;
    // Down to the last pages, which are for the calls themselves.
    descend(base + 4 * PAGE);
    println!("main stack: {} KiB, all used", size / 1024);
    descend(base - PAGE / 2);
    std::process::exit(SURVIVED)
}

fn stack_overflow_ends_the_process() {
    for case in [&OVERFLOW, &MAIN_OVERFLOW] {
        let status = run_self(case);
        if status != FAULTED {
            fail(&format!("{} process status: {status}", case[0]));
        }
    }
}

/// Cases of `std-rt.rs` and the exit status of each. The last one prints the
/// marker `STD_RT_OK`, so the others must have passed by then.
const RT_CASES: [(&str, i64); 7] = [
    ("ok", 0),
    ("code", 9),
    ("error", 1),
    ("panic", FAULTED),
    ("return-beside-a-sleeper", 10),
    ("exit-beside-a-sleeper", 11),
    ("flush", 12),
];

/// `std-rt` compares them with its own copy, `ARGUMENTS` there.
const RT_ARGUMENTS: [&str; 3] = ["arguments", "", "forty two"];

fn runtime() {
    for (case, expected) in RT_CASES {
        let status = run(RT_IMAGE, &[RT_IMAGE, case]);
        if status != expected {
            fail(&format!("rt {case} status: {status}"));
        }
    }
    // The end of the line that the last case left open.
    println!();
}

fn rt_command(arguments: &[&str]) -> Command {
    let mut command = Command::new(RT_IMAGE);
    command.args(arguments);
    command
}

fn started(mut command: Command) -> Child {
    command
        .spawn()
        .unwrap_or_else(|e| fail(&format!("process spawn: {e}")))
}

/// Wait with a limit, so that a child that does not end fails with its case.
fn ended(case: &str, child: &mut Child) -> ExitStatus {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status,
            Ok(None) if start.elapsed() < ANSWER_LIMIT => thread::sleep(POLL),
            Ok(None) => fail(&format!("process {case} did not end")),
            Err(e) => fail(&format!("process {case} wait: {e}")),
        }
    }
}

/// `spawn` and `status` must both refuse it, with this kind.
fn refused(case: &str, mut command: Command, kind: io::ErrorKind) {
    let spawned = command.spawn().map(drop);
    let status = command.status().map(drop);
    for result in [spawned, status] {
        if !matches!(&result, Err(e) if e.kind() == kind) {
            fail(&format!("process {case}: {result:?}"));
        }
    }
}

fn processes() {
    for (arguments, code) in [
        (&["ok"][..], 0),
        (&["code"], 9),
        (&["panic"], 1),
        (&["negative"], 255),
        (&RT_ARGUMENTS, 14),
    ] {
        let status = rt_command(arguments)
            .status()
            .unwrap_or_else(|e| fail(&format!("process {arguments:?}: {e}")));
        if status.code() != Some(code) || status.success() != (code == 0) {
            fail(&format!("process {arguments:?}: {status}"));
        }
    }

    let mut child = started(rt_command(&["code"]));
    let first = ended("code", &mut child);
    // Once it has ended, every call gives the same.
    must(
        first.code() == Some(9)
            && matches!(child.wait(), Ok(status) if status == first)
            && child.kill().is_ok(),
        "process wait after the end",
    );

    let mut child = started(rt_command(&["sleep"]));
    must(
        matches!(child.try_wait(), Ok(None)),
        "process try_wait of one that runs",
    );
    if let Err(e) = child.kill() {
        fail(&format!("process kill: {e}"));
    }
    let killed = ended("kill", &mut child);
    must(
        !killed.success() && killed.code().is_none(),
        "process killed is not success",
    );

    use io::ErrorKind::{NotFound, Unsupported};
    refused("missing", Command::new("/STDMISS.ELF"), NotFound);
    let changed = |change: fn(&mut Command) -> &mut Command| {
        let mut command = rt_command(&["ok"]);
        change(&mut command);
        command
    };
    refused("env", changed(|c| c.env("KEY", "value")), Unsupported);
    refused("cwd", changed(|c| c.current_dir("/STDMISS")), NotFound);
    refused(
        "own stdout",
        changed(|c| c.stderr(io::stdout())),
        Unsupported,
    );
}

/// More than twice what the largest pipe holds, so that the writer has to wait for
/// the reader.
const PIPE_BYTES: usize = 2 * MAX_CAPACITY + 1000;
/// How many are open at once. The kernel had room for 8 (issue #92).
const PIPES: usize = 40;

fn piped<T>(case: &str, result: io::Result<T>) -> T {
    result.unwrap_or_else(|e| fail(&format!("pipe {case}: {e}")))
}

/// Everything that could wait for ever does so in a child, for `finish`.
fn pipes() {
    let byte = |index: usize| (index % 251) as u8;
    let (mut reader, mut writer) = piped("create", io::pipe());
    let reading = child("pipe reader", move || {
        let mut late = [0; 4];
        piped("late read", reader.read_exact(&mut late));
        let mut rest = Vec::new();
        piped("read to the end", reader.read_to_end(&mut rest));
        (late, rest)
    });
    thread::sleep(POLL * 5);
    must(!reading.is_finished(), "pipe read did not wait");
    let writing = child("pipe writer", move || {
        piped("late write", writer.write_all(b"late"));
        let bytes: Vec<u8> = (0..PIPE_BYTES).map(byte).collect();
        piped("write", writer.write_all(&bytes));
    });
    finish("pipe writer", writing);
    let (late, rest) = finish("pipe reader", reading);
    must(&late == b"late", "pipe late bytes");
    must(
        rest.len() == PIPE_BYTES && (0..PIPE_BYTES).all(|index| rest[index] == byte(index)),
        "pipe bytes",
    );

    let (reader, mut writer) = piped("create", io::pipe());
    drop(reader);
    must(
        matches!(writer.write(b"x"), Err(e) if e.kind() == io::ErrorKind::BrokenPipe),
        "pipe without a reader",
    );
    drop(writer);

    // Each keeps its own bytes, and the second round has the memory of the first.
    for _ in 0..2 {
        let mut open: Vec<_> = (0..PIPES)
            .map(|_| piped("create beside others", io::pipe()))
            .collect();
        for (number, (_, writer)) in open.iter_mut().enumerate() {
            piped("write beside others", writer.write_all(&[number as u8; 3]));
        }
        for (number, (mut reader, writer)) in open.into_iter().enumerate() {
            drop(writer);
            let mut bytes = Vec::new();
            piped("read beside others", reader.read_to_end(&mut bytes));
            must(bytes == [number as u8; 3], "pipe bytes beside others");
        }
    }
}

/// The least and the most that a pipe holds, as in the kernel's
/// `fdtable/src/pipes.rs`. The memory that is free when it is made says which
/// power of two between them it is (issue #92).
const MIN_CAPACITY: usize = 4096;
const MAX_CAPACITY: usize = 65_536;
/// The lines of `std-rt`'s cases `print` and `both`, the same number as there.
const PRINTED_LINES: usize = 9000;
/// Enough for the child to start and to fill the pipe. It would print all of it
/// in this time if somebody read.
const NOBODY_READS: Duration = Duration::from_secs(2);

/// How many bytes this new pipe holds: it is filled, and then emptied again.
fn capacity_of(reader: u64, writer: u64) -> usize {
    let mut bytes = vec![0_u8; MAX_CAPACITY];
    let fill = || {
        // SAFETY: `write` reads this live buffer, passed with its length.
        unsafe {
            syscall(
                NR_WRITE,
                [writer, bytes.as_ptr() as u64, bytes.len() as u64],
            )
        }
    };
    let held = fill();
    let more = fill();
    if more != EAGAIN {
        fail(&format!("full pipe: it took {held} bytes and then {more}"));
    }
    // SAFETY: `read` writes into this live buffer, passed with its length.
    let count = unsafe {
        syscall(
            NR_READ,
            [reader, bytes.as_mut_ptr() as u64, bytes.len() as u64],
        )
    };
    let capacity = usize::try_from(held).unwrap_or(0);
    if count != held
        || !capacity.is_power_of_two()
        || !(MIN_CAPACITY..=MAX_CAPACITY).contains(&capacity)
    {
        fail(&format!("full pipe: it took {held} bytes and gave {count}"));
    }
    capacity
}

/// Start `std-rt` with the writing end of a pipe as its stdout, and read only
/// after the pipe is full. Returns how many bytes it printed, and how many the
/// pipe holds.
fn printing_into_a_full_pipe() -> (usize, usize) {
    let mut ends = [0_u64; 2];
    // SAFETY: `pipe_create` writes two `u64` into this live buffer of 16 bytes.
    let made = unsafe {
        syscall(
            NR_PIPE_CREATE,
            [ends.as_mut_ptr() as u64, size_of_val(&ends) as u64],
        )
    };
    if made != 0 {
        fail(&format!("full pipe: create: {made}"));
    }
    let [reader, writer] = ends;
    let capacity = capacity_of(reader, writer);
    let close = |end: u64, case: &str| {
        // SAFETY: `close` takes a descriptor, and no address.
        must(unsafe { syscall(NR_CLOSE, [end]) } == 0, case);
    };

    let argv = argument_block(&[RT_IMAGE, "print"]);
    // 0 and 2 are those of this process, so that a panic reaches the lane.
    let streams = [0, writer, 0];
    // SAFETY: `spawn_stdio` reads the path, the argument block and the map of
    // three `u64`: live buffers passed with their exact lengths.
    let pid = unsafe {
        syscall(
            NR_SPAWN_STDIO,
            [
                RT_IMAGE.as_ptr() as u64,
                RT_IMAGE.len() as u64,
                argv.as_ptr() as u64,
                argv.len() as u64,
                streams.as_ptr() as u64,
                size_of_val(&streams) as u64,
            ],
        )
    };
    if pid <= 0 {
        fail(&format!("full pipe: spawn: {pid}"));
    }
    // The child has its own. With this one open the pipe would never end.
    close(writer, "full pipe: close the writing end");

    thread::sleep(NOBODY_READS);
    let status = try_exit_status(pid);
    if status != EBUSY {
        fail(&format!("full pipe: the child did not wait: {status}"));
    }

    let mut printed = Vec::new();
    let mut chunk = vec![0_u8; MAX_CAPACITY];
    let start = Instant::now();
    loop {
        // SAFETY: `read` writes into this live buffer, passed with its length.
        let count = unsafe {
            syscall(
                NR_READ,
                [reader, chunk.as_mut_ptr() as u64, chunk.len() as u64],
            )
        };
        match count {
            0 => break,
            EAGAIN => thread::sleep(POLL),
            1.. => {
                // The first read takes all that the pipe holds.
                if printed.is_empty() && count != capacity as i64 {
                    fail(&format!("full pipe: it held {count} bytes of {capacity}"));
                }
                printed.extend_from_slice(&chunk[..count as usize]);
            }
            _ => fail(&format!("full pipe: read: {count}")),
        }
        must(start.elapsed() < ANSWER_LIMIT, "full pipe: it has no end");
    }
    close(reader, "full pipe: close the reading end");

    all_lines("full pipe", &printed, "printed line");
    let status = exit_status("full pipe", pid);
    if status != 0 {
        fail(&format!("full pipe: exit status {status}"));
    }
    (printed.len(), capacity)
}

/// `std-rt` printed these lines, all of them and in order.
fn all_lines(case: &str, printed: &[u8], line: &str) {
    let expected: String = (0..PRINTED_LINES)
        .map(|number| format!("{line} {number}\n"))
        .collect();
    if expected.len() <= 2 * MAX_CAPACITY {
        fail(&format!("{case}: too little to fill a pipe"));
    }
    if printed != expected.as_bytes() {
        let same = printed.iter().zip(expected.as_bytes());
        let same = same.take_while(|(got, want)| got == want).count();
        let (got, want) = (printed.len(), expected.len());
        fail(&format!(
            "{case}: {got} bytes of {want}, the first {same} right"
        ));
    }
}

/// The exit status that `std-rt` gives after its case `copy`.
const COPIED: i32 = 15;

/// It ended with this status and printed this, and nothing to stderr.
fn copied(case: &str, output: io::Result<Output>, text: &str) {
    match output {
        Ok(output)
            if output.status.code() == Some(COPIED)
                && output.stdout == text.as_bytes()
                && output.stderr.is_empty() => {}
        other => fail(&format!("output {case}: {other:?}")),
    }
}

/// Returns how many bytes came from the two full streams.
fn output() -> usize {
    let both = rt_command(&["both"])
        .output()
        .unwrap_or_else(|e| fail(&format!("output: {e}")));
    all_lines("output stderr", &both.stderr, "error line");
    all_lines("output stdout", &both.stdout, "printed line");
    must(both.status.code() == Some(0), "output status");

    // Without a word about it, the input of `output` is null: it ends at once.
    copied("null input", rt_command(&["copy"]).output(), "");

    let mut copy = rt_command(&["copy"]);
    copy.stdin(Stdio::piped());
    copy.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = started(copy);
    let Some(mut input) = child.stdin.take() else {
        fail("output: no input pipe");
    };
    if let Err(e) = input.write_all(b"through two pipes") {
        fail(&format!("output: write to the child: {e}"));
    }
    drop(input);
    copied("piped input", child.wait_with_output(), "through two pipes");

    // More than a pipe holds, and nobody has to read it.
    let mut silent = rt_command(&["both"]);
    silent.stdout(Stdio::null()).stderr(Stdio::null());
    let status = ended("null streams", &mut started(silent));
    must(status.success(), "output to null streams");

    // The child cannot print all of it before this end closes.
    let mut unread = rt_command(&["print"]);
    unread.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = started(unread);
    drop(child.stdout.take());
    let ended = child
        .wait_with_output()
        .unwrap_or_else(|e| fail(&format!("output without a reader: {e}")));
    let message = String::from_utf8_lossy(&ended.stderr);
    let expected = "failed printing to stdout: the reading end of the pipe is closed";
    if ended.status.success() || !message.contains(expected) {
        fail(&format!("output without a reader: {ended:?}"));
    }
    both.stdout.len() + both.stderr.len()
}

/// A pipe that the parent already has is a child's stdin (issue #78, S3): the
/// child reads what the parent wrote into it, and ends when the parent closes it.
fn existing_pipe() {
    let (reader, mut writer) =
        std::io::pipe().unwrap_or_else(|e| fail(&format!("existing pipe: {e}")));
    let mut copy = rt_command(&["copy"]);
    copy.stdin(reader);
    copy.stdout(Stdio::piped()).stderr(Stdio::piped());
    let child = started(copy);
    if let Err(e) = writer.write_all(b"through a pipe the parent has") {
        fail(&format!("existing pipe: write: {e}"));
    }
    drop(writer);
    copied(
        "existing pipe",
        child.wait_with_output(),
        "through a pipe the parent has",
    );
}

const SHARED_PATH: &str = "/STDSHARE.TXT";
/// What `std-rt` prints in its case `shared`, and the exit status it gives then.
const SHARED_TEXT: &str = "through a shared file";
const SHARED_STATUS: i32 = 17;
/// What this process writes before the child does.
const BEFORE: &str = "parent ";

/// A file is a child's stream (issue #78, S3), and both have one position. `std`
/// cannot keep a `File` that it gave away, so the first half uses the raw calls: the
/// position that the child moved is asked for on this process's own descriptor.
fn file_as_stream() {
    // Reading and writing, a new file, and empty.
    const FLAGS: u64 = 2 | 0x40 | 0x200;
    const FROM_HERE: u64 = 1;
    let write = |fd: u64, text: &str| {
        // SAFETY: `write` reads this live text, passed with its length.
        let count = unsafe { syscall(NR_WRITE, [fd, text.as_ptr() as u64, text.len() as u64]) };
        must(count == text.len() as i64, "file stream: write");
    };
    // SAFETY: `open` reads the path, a live buffer passed with its length.
    let opened = unsafe {
        let path = SHARED_PATH;
        syscall(NR_OPEN, [path.as_ptr() as u64, path.len() as u64, FLAGS])
    };
    let Ok(fd) = u64::try_from(opened) else {
        fail(&format!("file stream: open: {opened}"));
    };
    write(fd, BEFORE);
    let argv = argument_block(&[RT_IMAGE, "shared"]);
    let streams = [0, fd, 0];
    // SAFETY: `spawn_stdio` reads the path, the argument block and the map of
    // three `u64`: live buffers passed with their exact lengths.
    let pid = unsafe {
        syscall(
            NR_SPAWN_STDIO,
            [
                RT_IMAGE.as_ptr() as u64,
                RT_IMAGE.len() as u64,
                argv.as_ptr() as u64,
                argv.len() as u64,
                streams.as_ptr() as u64,
                size_of_val(&streams) as u64,
            ],
        )
    };
    if pid <= 0 {
        fail(&format!("file stream: spawn: {pid}"));
    }
    let status = exit_status("file stream", pid);
    must(status == i64::from(SHARED_STATUS), "file stream: status");
    // SAFETY: `fs_seek` takes three numbers, and no address.
    let position = unsafe { syscall(NR_SEEK, [fd, 0, FROM_HERE]) };
    if position != (BEFORE.len() + SHARED_TEXT.len()) as i64 {
        fail(&format!("file stream: position {position}"));
    }
    // The child has ended and closed its own; this one is still good.
    write(fd, " and back");
    // SAFETY: `close` takes a descriptor, and no address.
    must(
        unsafe { syscall(NR_CLOSE, [fd]) } == 0,
        "file stream: close",
    );
    let text = format!("{BEFORE}{SHARED_TEXT} and back");
    shared_file_has("raw", &text);

    if let Err(e) = file_as_stream_of_command() {
        fail(&format!("file stream: {e}"));
    }
}

fn shared_file_has(case: &str, text: &str) {
    match fs::read_to_string(SHARED_PATH) {
        Ok(got) if got == text => {}
        other => fail(&format!("file stream {case}: {other:?}")),
    }
}

/// The same through `Command`: two children write one after the other, and a third
/// one reads from where this process stopped.
fn file_as_stream_of_command() -> io::Result<()> {
    let mut output = File::create(SHARED_PATH)?;
    output.write_all(BEFORE.as_bytes())?;
    let mut shared = rt_command(&["shared"]);
    shared.stdout(output);
    for _ in 0..2 {
        let status = ended("file stream", &mut shared.spawn()?);
        must(status.code() == Some(SHARED_STATUS), "file stream: status");
    }
    drop(shared);
    shared_file_has("twice", &format!("{BEFORE}{SHARED_TEXT}{SHARED_TEXT}"));

    let mut input = File::open(SHARED_PATH)?;
    input.seek(SeekFrom::Start((BEFORE.len() + SHARED_TEXT.len()) as u64))?;
    let mut copy = rt_command(&["copy"]);
    copy.stdin(input);
    copied("from a file", copy.output(), SHARED_TEXT);
    drop(copy);

    let mut wrong = rt_command(&["shared"]);
    wrong.stdout(File::open(SHARED_PATH)?);
    let kind = io::ErrorKind::PermissionDenied;
    refused("a file that is open for reading as stdout", wrong, kind);
    // The kernel refuses this while any process has the file open.
    fs::remove_file(SHARED_PATH)
}

/// What a file holds (`DATA_CAP` of the kernel's `filestore`).
const FILE_CAP: usize = 32 * 1024;
const FULL_PATH: &str = "/STDFULL.TXT";

/// A file that can hold no more is `StorageFull`, for `write` and for a child that
/// prints into it, and never the `BrokenPipe` of a pipe without a reader.
fn full_file() -> io::Result<()> {
    let mut file = File::create(FULL_PATH)?;
    file.write_all(&[b'x'; FILE_CAP])?;
    let result = file.write(b"y");
    if !matches!(&result, Err(e) if e.kind() == io::ErrorKind::StorageFull) {
        fail(&format!("full file: write: {result:?}"));
    }
    let mut print = rt_command(&["full"]);
    print.stdout(file).stderr(Stdio::piped());
    let child = print.spawn()?;
    drop(print);
    let ended = child.wait_with_output()?;
    let message = String::from_utf8_lossy(&ended.stderr);
    let expected = "failed printing to stdout: no space left on device";
    if ended.status.success() || !message.contains(expected) {
        fail(&format!("full file: println: {ended:?}"));
    }
    let kept = fs::read(FULL_PATH)?;
    must(
        kept.len() == FILE_CAP && kept.iter().all(|byte| *byte == b'x'),
        "full file: contents",
    );
    fs::remove_file(FULL_PATH)
}

/// Not how many files there can be: the disk or the memory decides that, and no call
/// tells it. Only so that a volume that is never full ends the check.
const TOO_MANY_FILES: usize = 1 << 16;
const MANY_DIR: &str = "/STDMANY";

/// One more file than the volume has places for is `StorageFull`, and so is a
/// directory. Nothing is made then, what is there still opens, and a place that is
/// given back can be used. The listing has every file, in as many calls as it takes.
/// Returns how many files there was room for.
fn full_volume() -> io::Result<usize> {
    let path = |index: usize| format!("{MANY_DIR}/{index}.TXT");
    let is_full = |result: io::Result<()>, case: &str| {
        if !matches!(&result, Err(e) if e.kind() == io::ErrorKind::StorageFull) {
            fail(&format!("full volume: {case}: {result:?}"));
        }
    };
    fs::create_dir(MANY_DIR)?;
    let mut count = 0;
    let refused = loop {
        match File::create_new(path(count)) {
            Ok(_) => count += 1,
            Err(e) => break e,
        }
        must(count < TOO_MANY_FILES, "full volume: it never was");
    };
    is_full(Err(refused), "new file");
    must(count > 0, "full volume: no place for the first file");
    is_full(File::create(path(count)).map(drop), "create");
    is_full(fs::create_dir("/STDMORE"), "new directory");
    let missing = File::open(path(count));
    must(
        matches!(&missing, Err(e) if e.kind() == io::ErrorKind::NotFound),
        "full volume: the refused file is there",
    );
    drop(File::create(path(0))?);
    fs::remove_file(path(0))?;
    drop(File::create_new(path(0))?);
    let mut listed = vec![false; count];
    for entry in fs::read_dir(MANY_DIR)? {
        let name = entry?.file_name();
        let index = name.to_str().and_then(|name| name.strip_suffix(".TXT"));
        let index = index.and_then(|index| index.parse::<usize>().ok());
        let seen = index.and_then(|index| listed.get_mut(index));
        must(
            seen.is_some_and(|seen| !std::mem::replace(seen, true)),
            "full volume: listed twice or never made",
        );
    }
    must(
        listed.iter().all(|&seen| seen),
        "full volume: the listing is cut",
    );
    for index in 0..count {
        fs::remove_file(path(index))?;
    }
    fs::remove_dir(MANY_DIR)?;
    Ok(count)
}

/// The kind of an error, or a failed case.
fn has_kind<T>(case: &str, result: io::Result<T>, kind: io::ErrorKind) {
    match result {
        Err(e) if e.kind() == kind => {}
        Err(e) => fail(&format!("{case}: {e}")),
        Ok(_) => fail(&format!("{case}: no error")),
    }
}

const PATHS_DIR: &str = "/STDPATHS";

/// The current directory and what is seen from it. It ends in `/` again.
fn paths() -> io::Result<()> {
    use io::ErrorKind::{AlreadyExists, InvalidInput, NotADirectory, NotFound, ResourceBusy};
    let here = |directory: &str| {
        must(
            matches!(env::current_dir(), Ok(path) if path == Path::new(directory)),
            directory,
        );
    };
    here("/");
    must(fs::metadata("/")?.is_dir(), "paths: metadata of /");
    must(File::open("/")?.metadata()?.is_dir(), "paths: open /");
    must(Path::new("/A").is_absolute(), "paths: an absolute path");
    must(Path::new("A").is_relative(), "paths: a relative path");

    fs::create_dir_all("STDPATHS/ONE/TWO")?;
    env::set_current_dir("STDPATHS/./ONE//")?;
    here("/STDPATHS/ONE");
    fs::write("A.TXT", b"relative")?;
    must(
        fs::read("/STDPATHS/ONE/A.TXT")? == b"relative",
        "paths: a relative file",
    );
    must(
        fs::read("TWO/../../ONE/./A.TXT")? == b"relative",
        "paths: dots in a path",
    );
    must(
        fs::canonicalize("TWO/../A.TXT")? == Path::new("/STDPATHS/ONE/A.TXT"),
        "paths: canonicalize",
    );
    must(
        std::path::absolute("B.TXT")? == Path::new("/STDPATHS/ONE/B.TXT"),
        "paths: absolute",
    );
    must(
        fs::canonicalize("../../../..")? == Path::new("/"),
        "paths: above /",
    );
    fs::rename("A.TXT", "TWO/B.TXT")?;
    let listed: Vec<PathBuf> = fs::read_dir(".")?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<_>>()?;
    must(listed == [Path::new("./TWO")], "paths: a relative listing");

    has_kind("paths: missing", fs::canonicalize("NONE"), NotFound);
    has_kind("paths: missing/..", fs::metadata("NONE/../TWO"), NotFound);
    has_kind("paths: empty", File::open(""), NotFound);
    has_kind("paths: nul", File::open("A\0B"), InvalidInput);
    has_kind("paths: file/", fs::metadata("TWO/B.TXT/"), NotADirectory);
    has_kind("paths: file/..", File::open("TWO/B.TXT/.."), NotADirectory);
    has_kind(
        "paths: list a file",
        fs::read_dir("TWO/B.TXT"),
        NotADirectory,
    );
    let to_a_file = env::set_current_dir("TWO/B.TXT");
    has_kind("paths: go to a file", to_a_file, NotADirectory);
    has_kind("paths: go nowhere", env::set_current_dir("NONE"), NotFound);
    has_kind("paths: make /", fs::create_dir("/"), AlreadyExists);
    has_kind("paths: remove /", fs::remove_dir("/"), ResourceBusy);
    here("/STDPATHS/ONE");

    // What is beside it, with a name that begins the same, stays.
    fs::create_dir("/STDPATHS2")?;
    let of_a_file = fs::remove_dir_all("TWO/B.TXT");
    has_kind("paths: remove_dir_all of a file", of_a_file, NotADirectory);
    fs::remove_dir_all(PATHS_DIR)?;
    has_kind("paths: removed", fs::metadata(PATHS_DIR), NotFound);
    has_kind("paths: again", fs::remove_dir_all(PATHS_DIR), NotFound);
    fs::remove_dir("/STDPATHS2")?;
    // This process was in there.
    has_kind("paths: here is gone", env::current_dir(), NotFound);
    has_kind("paths: in no place", File::create("C.TXT"), NotFound);
    env::set_current_dir("/")?;
    here("/");
    Ok(())
}

/// The exit status that `std-rt` gives when it began without variables and in `/`.
const EMPTY_SURROUNDINGS: i32 = 19;

/// Variables of this process, which its children do not get. None is left at the end.
fn environment() -> io::Result<()> {
    use io::ErrorKind::Unsupported;
    let set = |name: &str, value: &str| {
        // SAFETY: `std` keeps the variables behind a lock here, and nothing else in
        // this process reads them.
        unsafe { env::set_var(name, value) };
    };
    // SAFETY: as above.
    let remove = |name: &str| unsafe { env::remove_var(name) };
    must(env::vars_os().next().is_none(), "env: not empty at first");
    must(env::temp_dir() == Path::new("/tmp"), "env: temp_dir");
    must(env::home_dir().is_none(), "env: home_dir of nobody");

    set("ONE", "1");
    set("HOME", "/HOMES/ME");
    set("TMPDIR", "/TMPS");
    set("ONE", "uno = 1");
    let expected = [
        ("ONE", "uno = 1"),
        ("HOME", "/HOMES/ME"),
        ("TMPDIR", "/TMPS"),
    ];
    let expected = expected.map(|(name, value)| (name.to_string(), value.to_string()));
    must(env::vars().eq(expected), "env: vars");
    must(
        matches!(env::var("ONE").as_deref(), Ok("uno = 1")),
        "env: var",
    );
    must(
        env::var_os("TWO").is_none() && env::var_os("ONE=").is_none(),
        "env: a variable that is not there",
    );
    must(
        env::home_dir().as_deref() == Some(Path::new("/HOMES/ME")),
        "env: home_dir",
    );
    must(env::temp_dir() == Path::new("/TMPS"), "env: temp_dir set");

    // The child would get the variables on Unix, and it cannot here.
    refused("inherited variables", rt_command(&["ok"]), Unsupported);
    let empty = |case: &str, change: &dyn Fn(&mut Command)| {
        let mut command = rt_command(&["surroundings"]);
        change(&mut command);
        let status = ended(case, &mut started(command));
        if status.code() != Some(EMPTY_SURROUNDINGS) {
            fail(&format!("env: {case}: {status}"));
        }
    };
    empty("env_clear", &|command| {
        command.env_clear();
    });
    empty("env_remove", &|command| {
        for name in ["ONE", "HOME", "TMPDIR", "NONE"] {
            command.env_remove(name);
        }
    });
    for name in ["ONE", "HOME", "TMPDIR"] {
        remove(name);
    }
    must(env::vars_os().next().is_none(), "env: remove_var");

    // The child begins in `/`, and only there.
    fs::create_dir("/STDCWD")?;
    env::set_current_dir("/STDCWD")?;
    refused("inherited directory", rt_command(&["ok"]), Unsupported);
    empty("current_dir", &|command| {
        command.current_dir("/");
    });
    empty("current_dir ..", &|command| {
        command.current_dir("..");
    });
    env::set_current_dir("/")?;
    let mut elsewhere = rt_command(&["ok"]);
    elsewhere.current_dir("/STDCWD");
    refused("another directory", elsewhere, Unsupported);
    fs::remove_dir("/STDCWD")?;

    let list = env::join_paths(["/A", "", "B C"]).map_err(io::Error::other)?;
    must(list == "/A::B C", "env: join_paths");
    must(
        env::split_paths(&list).eq(["/A", "", "B C"].map(PathBuf::from)),
        "env: split_paths",
    );
    must(env::join_paths(["A:B"]).is_err(), "env: join a separator");
    Ok(())
}

const CLONE_PATH: &str = "/STDCLONE.TXT";

/// A clone is the same open file, or the same end of a pipe.
fn clones() -> io::Result<()> {
    let mut file = File::create_new(CLONE_PATH)?;
    let mut clone = file.try_clone()?;
    file.write_all(b"one ")?;
    clone.write_all(b"two ")?;
    must(file.stream_position()? == 8, "clone: one position");
    drop(file);
    clone.write_all(b"three")?;
    // The kernel removes no file that is open.
    must(fs::remove_file(CLONE_PATH).is_err(), "clone: still open");
    drop(clone);
    must(
        fs::read(CLONE_PATH)? == b"one two three",
        "clone: what both wrote",
    );
    fs::remove_file(CLONE_PATH)?;

    let (mut reader, mut writer) = io::pipe()?;
    let mut other = writer.try_clone()?;
    writer.write_all(b"one ")?;
    drop(writer);
    other.write_all(b"two")?;
    let mut first = [0; 4];
    reader.try_clone()?.read_exact(&mut first)?;
    drop(other);
    let mut rest = Vec::new();
    // It ends, so no writer is left.
    reader.read_to_end(&mut rest)?;
    must(&first == b"one " && rest == b"two", "clone: pipe bytes");

    // Both streams of a child in one pipe, as `2>&1` has them.
    let (mut reader, writer) = io::pipe()?;
    let mut panics = rt_command(&["panic"]);
    panics.stdout(writer.try_clone()?).stderr(writer);
    let mut child = panics.spawn()?;
    drop(panics);
    let mut printed = String::new();
    reader.read_to_string(&mut printed)?;
    must(
        printed.contains("expected: main panicked"),
        "clone: a pipe for two streams",
    );
    must(
        ended("clone", &mut child).code() == Some(1),
        "clone: status",
    );
    Ok(())
}

/// What `std-rt`'s case `long` reads, the same number as there, and its exit status.
const LONG_BYTES: usize = 200_000;
const LONG_MATCH: i32 = 18;

fn long_input() -> io::Result<()> {
    let bytes: Vec<u8> = (0..LONG_BYTES).map(|index| (index % 251) as u8).collect();
    let mut command = rt_command(&["long"]);
    command.stdin(Stdio::piped());
    let mut child = command.spawn()?;
    let Some(mut input) = child.stdin.take() else {
        fail("long stdin: no input pipe");
    };
    input.write_all(&bytes)?;
    drop(input);
    let status = ended("long stdin", &mut child);
    if status.code() != Some(LONG_MATCH) {
        fail(&format!("long stdin: {status}"));
    }
    Ok(())
}

/// The short arguments of `std-rt`'s case `many`, the same number as there.
const MANY: usize = 500;
/// The bytes of arguments that the kernel takes for that case, with the NUL after
/// each (`argv_fits` in `mmpolicy/src/stack.rs`): all that a record of `proc_args`
/// has room for beside its header and an offset for each argument. A quarter of the
/// child's stack is more than that where at least 64 MiB are free for programs, as
/// on the lane's machine.
const ARGV_CAP: usize = u16::MAX as usize - 8 - 2 * (MANY + 3);
/// The exit status that `std-rt` gives after that case.
const MANY_MATCH: i32 = 16;

/// Returns how many arguments the child got.
fn many_arguments() -> usize {
    let mut arguments = vec!["many".to_string()];
    arguments.extend((0..MANY).map(|number| format!("argument {number}")));
    let mut used = RT_IMAGE.len() + 1;
    used += arguments.iter().map(|one| one.len() + 1).sum::<usize>();
    // The last one takes all that is left, but for its NUL.
    arguments.push("x".repeat(ARGV_CAP - used - 1));

    let with = |arguments: &[String]| {
        let mut command = Command::new(RT_IMAGE);
        command.args(arguments);
        command
    };
    let status = ended("many arguments", &mut started(with(&arguments)));
    if status.code() != Some(MANY_MATCH) {
        fail(&format!("many arguments: {status}"));
    }
    if let Some(last) = arguments.last_mut() {
        last.push('x');
    }
    refused(
        "arguments that do not fit",
        with(&arguments),
        io::ErrorKind::ArgumentListTooLong,
    );
    arguments.len() + 1
}

/// Fail loud: the lane greps for this exact prefix and turns it red.
fn fail(case: &str) -> ! {
    println!("STD_SMOKE_FAIL: {case}");
    std::process::exit(1)
}

fn must(condition: bool, case: &str) {
    if !condition {
        fail(case);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn main() -> ! {
    // The processes that steps 10 and 11 start. The boot module has no arguments.
    let arguments: Vec<String> = std::env::args().collect();
    if arguments == OVERFLOW {
        overflow_a_stack();
    }
    if arguments == MAIN_OVERFLOW {
        overflow_the_main_stack();
    }
    if !arguments.is_empty() {
        if arguments != ARGUMENTS {
            fail(&format!("args differ: {arguments:?}"));
        }
        std::process::exit(ARGUMENTS_MATCH);
    }

    // 1. format! — the whole std formatting machinery over `String`.
    let mut report = String::new();
    if write!(&mut report, "{},{}", 3, 5).is_err() {
        fail("format write to String");
    }
    let rendered = format!("{report}+{}={}", 8, 16);
    must(rendered == "3,5+8=16", "format render");
    println!("STD_LINKED_FORMAT_OK {rendered}");

    // 2. alloc — growth through the arena-backed GlobalAlloc (patch 0011)
    //    plus HashMap's fail-closed random keys (patch 0004); the drops
    //    give the blocks back to the arena.
    let mut values: Vec<u64> = Vec::new();
    for index in 0..8_192u64 {
        values.push(index * 3);
    }
    let expected_sum = 3 * (8_192u64 * 8_191 / 2);
    must(values.len() == 8_192, "vec length");
    must(values[8_191] == 8_191 * 3, "vec tail element");
    must(
        values.iter().copied().sum::<u64>() == expected_sum,
        "vec sum",
    );
    let mut map: HashMap<&str, u64> = HashMap::new();
    map.insert("sum", expected_sum);
    must(map.get("sum").copied() == Some(expected_sum), "map lookup");
    let mut text = String::new();
    for _ in 0..256 {
        text.push_str("std-smoke ");
    }
    must(text.len() == 256 * "std-smoke ".len(), "string growth");
    let vec_bytes = values.len() * core::mem::size_of::<u64>();
    let string_bytes = text.len();
    drop(values);
    drop(map);
    drop(text);
    println!("STD_LINKED_ALLOC_OK vec_bytes={vec_bytes} string_bytes={string_bytes}");

    // 3. fs — `std::fs` over the kernel volume (patch 0010).
    let bytes = fs_round_trip().unwrap_or_else(|e| fail(&format!("fs call: {e}")));
    println!("STD_LINKED_FS_OK bytes={bytes}");

    // 4. thread spawn/join — issue #2's per-thread keys: main installs
    //    0xA on its own table; the child must read 0 (its table starts
    //    zeroed — a process-global table would hand it 0xA, the exact
    //    condition that used to abort spawn), write 0xB, and main's value
    //    must survive the child's join and exit.
    IDENT.set(0xA);
    let worker = std::thread::spawn(|| {
        let before = IDENT.with(|value| value.get());
        IDENT.with(|value| value.set(0xB));
        let after = IDENT.with(|value| value.get());
        (before, after)
    });
    let joined = match worker.join() {
        Ok(pair) => pair,
        Err(_) => fail("thread join"),
    };
    must(joined == (0, 0xB), "child key identity");
    must(
        IDENT.with(|value| value.get()) == 0xA,
        "main key identity survives",
    );
    println!("STD_LINKED_THREAD_OK child={joined:?} main=0xa");

    // 5. time and arguments.
    let start = Instant::now();
    std::thread::sleep(Duration::from_millis(50));
    must(
        start.elapsed() >= Duration::from_millis(50),
        "instant advances",
    );
    let epoch = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_else(|_| fail("system time before the epoch"));
    must(epoch.as_secs() > 1_000_000_000, "system time");
    println!("STD_LINKED_TIME_OK args={}", std::env::args().count());

    // 6. the allocator's two limits.
    arena();
    println!("STD_ALLOC_ARENA_OK live={LIVE_BLOCKS} cycles={CYCLES}");
    println!("STD_ALLOC_PIECES_OK {}", many_pieces());

    // 7. stderr. One write, so that the line arrives whole or not at all.
    if let Err(e) = io::stderr().write_all(b"STD_STDERR_OK\n") {
        fail(&format!("stderr write: {e}"));
    }

    // 8. HashMap and the random bytes behind it.
    hash_map();
    println!("STD_HASHMAP_OK entries={MAP_ENTRIES}");

    // 9. stdin.
    println!("STD_STDIN_WAITING");
    let line = typed_line();
    if line != TYPED {
        fail(&format!("stdin line: {line:?}"));
    }
    println!("STD_STDIN_OK line={line}");

    // 10. arguments with a value.
    let status = run_self(&ARGUMENTS);
    if status != i64::from(ARGUMENTS_MATCH) {
        fail(&format!("args process status: {status}"));
    }
    println!("STD_ARGS_OK count={}", ARGUMENTS.len());

    // 11. synchronization between threads.
    mutex();
    condvar();
    rwlock();
    once();
    channel();
    channel_timeout();
    named_thread();
    tls_destructor();
    detached_threads();
    scopes_without_join();
    stack_overflow_ends_the_process();
    println!(
        "STD_SYNC_OK increments={} messages={MESSAGES}",
        CHILDREN * INCREMENTS
    );
    barrier();
    println!("STD_BARRIER_OK waiters={WAITERS} rounds={ROUNDS}");

    // 12. a program that starts through `lang_start`.
    runtime();

    // 13. processes through `std`.
    processes();
    println!("STD_PROCESS_OK");

    // 14. pipes between threads.
    pipes();
    println!("STD_PIPE_OK bytes={PIPE_BYTES}");

    // 15. a child that prints into a pipe that nobody reads yet.
    let (bytes, capacity) = printing_into_a_full_pipe();
    println!("STD_PIPE_FULL_OK bytes={bytes} capacity={capacity}");

    // 16. what a child prints, taken by `Command::output`.
    let bytes = output();
    println!("STD_OUTPUT_OK bytes={bytes}");

    // 16b. a pipe the parent already has, as the child's stdin.
    existing_pipe();
    println!("STD_EXISTING_PIPE_OK");

    // 16c. a file as a child's stream, with one position for both.
    file_as_stream();
    println!("STD_FILE_STDIO_OK");

    // 16d. a file that can hold no more, written and printed into.
    full_file().unwrap_or_else(|e| fail(&format!("full file: {e}")));
    println!("STD_FULL_FILE_OK");

    // 16e. a volume that has no place for one more file.
    let count = full_volume().unwrap_or_else(|e| fail(&format!("full volume: {e}")));
    println!("STD_FULL_OPEN_OK files={count}");

    // 16f. the current directory and relative paths.
    paths().unwrap_or_else(|e| fail(&format!("paths: {e}")));
    println!("STD_PATHS_OK");

    // 16g. variables, and what a child begins with.
    environment().unwrap_or_else(|e| fail(&format!("env: {e}")));
    println!("STD_ENV_OK");

    // 16h. a file and the ends of a pipe under two names.
    clones().unwrap_or_else(|e| fail(&format!("clone: {e}")));
    println!("STD_CLONE_OK");

    // 16i. a stdin buffer over what one call takes.
    long_input().unwrap_or_else(|e| fail(&format!("long stdin: {e}")));
    println!("STD_STDIN_LONG_OK bytes={LONG_BYTES}");

    // 17. as many arguments as fit.
    let count = many_arguments();
    println!("STD_ARGS_MANY_OK count={count} bytes={ARGV_CAP}");

    // 18. exit status — every check above passed, so the status is 0.
    println!("STD_LINKED_EXIT_OK status=0");
    std::process::exit(0)
}
