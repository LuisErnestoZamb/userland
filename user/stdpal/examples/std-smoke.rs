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
//!    write, seek, truncate, rename, list and remove, byte-exact;
//! 4. `STD_LINKED_THREAD_OK` — `std::thread::spawn`/`join` with issue #2's
//!    per-thread key values: the child starts on its own zeroed table
//!    (reads `0`, not main's `0xA`), writes `0xB`, and main's value
//!    survives the child's exit — the exact condition that used to abort
//!    `spawn` inside `ThreadInit::init`;
//! 5. `STD_LINKED_TIME_OK` — `Instant` advances across `thread::sleep` and
//!    `SystemTime` is after 2001, with the argument count `std::env::args`
//!    reports (patch `0009`; a boot module has none);
//! 6. `STD_LINKED_EXIT_OK` — every check passed, so the exit status is 0
//!    and the process leaves through std's real exit path (patch `0008`'s
//!    TLS-destructor walk, then kernel exit syscall 1), which the kernel
//!    answers with `USER_RETURN_OK`.
//!
//! Any failed check prints `STD_SMOKE_FAIL: <case>` and exits 1 — the
//! lane treats that line as fatal, so a wrong-but-loud run can never be
//! mistaken for a pass.
#![feature(restricted_std)]
#![no_main]

use std::cell::Cell;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read as _, Seek as _, SeekFrom, Write as _};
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
    Ok(PAYLOAD.len())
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

    // 6. exit status — every check above passed, so the status is 0.
    println!("STD_LINKED_EXIT_OK status=0");
    std::process::exit(0)
}
