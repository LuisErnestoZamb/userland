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
//!    and more alloc/free cycles than the address window has pages: both fail
//!    with one mapping per allocation;
//! 7. `STD_STDERR_OK` — the marker itself is written through `io::stderr`,
//!    and nowhere else, so its arrival is the proof;
//! 8. `STD_HASHMAP_OK` — a `HashMap` with every key and value checked, seeded
//!    by `random_bytes` (45), which is also read directly;
//! 9. `STD_STDIN_WAITING`, then `STD_STDIN_OK` — the lane types `42` and Enter
//!    when it sees the first one, and `io::stdin` must read exactly that;
//! 10. `STD_ARGS_OK` — this program starts itself again (`spawn_path`, 61) with
//!     arguments; the second process compares what `std::env::args` gives it
//!     and reports through its exit status;
//! 11. `STD_LINKED_EXIT_OK` — every check passed, so the exit status is 0
//!    and the process leaves through std's real exit path (patch `0008`'s
//!    TLS-destructor walk, then kernel exit syscall 1), which the kernel
//!    answers with `USER_RETURN_OK`.
//!
//! Any failed check prints `STD_SMOKE_FAIL: <case>` and exits 1 — the
//! lane treats that line as fatal, so a wrong-but-loud run can never be
//! mistaken for a pass.
#![feature(random, restricted_std)]
#![no_main]

use std::cell::Cell;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::hint::black_box;
use std::io::{self, Read as _, Seek as _, SeekFrom, Write as _};
use std::random::{Rng as _, SystemRng};
use std::string::String;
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

/// The kernel's limits for one process (`mmpolicy`): live mappings, and pages of
/// the address window, which are never handed out twice.
const MAX_LIVE_VMAS: usize = 38;
const WINDOW_PAGES: usize = 1024;

const LIVE_BLOCKS: usize = 64;
const CYCLES: usize = 2 * WINDOW_PAGES;
const _: () = assert!(LIVE_BLOCKS > MAX_LIVE_VMAS && CYCLES > WINDOW_PAGES);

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
    for cycle in 0..CYCLES {
        let (len, fill) = (SIZES[cycle % SIZES.len()], cycle as u8);
        must(holds(&block(len, fill), len, fill), "arena cycle contents");
    }
    must(intact(&live), "arena live blocks after the cycles");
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

const NR_WAITPID: u64 = 23;
const NR_SPAWN_PATH: u64 = 61;
const EBUSY: i64 = -16;

/// The kernel's name for the boot module `hello`, which is this program.
const SELF_IMAGE: &[u8] = b"/GIT.ELF";
const ARGUMENTS: [&str; 3] = ["std-smoke", "--value", "forty two"];
/// Neither success nor what `fail` gives, so only the comparison yields it.
const ARGUMENTS_MATCH: i32 = 7;

/// `std::process::Command` is not ported, so starting a process is a raw call.
///
/// # Safety
///
/// `nr` is a system call that takes these arguments; an address among them is
/// followed by the length of a buffer that is live for the whole call.
unsafe fn syscall(nr: u64, args: [u64; 4]) -> i64 {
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
            options(nostack),
        );
    }
    result
}

/// Start this program again with `ARGUMENTS` and return its exit status.
fn run_self_with_arguments() -> i64 {
    let mut argv = Vec::new();
    for argument in ARGUMENTS {
        argv.extend_from_slice(argument.as_bytes());
        argv.push(0);
    }
    // SAFETY: `spawn_path` reads the path and the argument block, two live
    // buffers passed with their exact lengths.
    let pid = unsafe {
        syscall(
            NR_SPAWN_PATH,
            [
                SELF_IMAGE.as_ptr() as u64,
                SELF_IMAGE.len() as u64,
                argv.as_ptr() as u64,
                argv.len() as u64,
            ],
        )
    };
    if pid <= 0 {
        fail(&format!("args spawn: {pid}"));
    }
    let start = Instant::now();
    loop {
        // SAFETY: `waitpid` takes a pid and options, and no address.
        let status = unsafe { syscall(NR_WAITPID, [pid as u64, 0, 0, 0]) };
        if status != EBUSY {
            return status;
        }
        must(start.elapsed() < ANSWER_LIMIT, "args process did not end");
        std::thread::sleep(POLL);
    }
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
    // The process that step 10 starts. The boot module has no arguments.
    let arguments: Vec<String> = std::env::args().collect();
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
    let status = run_self_with_arguments();
    if status != i64::from(ARGUMENTS_MATCH) {
        fail(&format!("args process status: {status}"));
    }
    println!("STD_ARGS_OK count={}", ARGUMENTS.len());

    // 11. exit status — every check above passed, so the status is 0.
    println!("STD_LINKED_EXIT_OK status=0");
    std::process::exit(0)
}
