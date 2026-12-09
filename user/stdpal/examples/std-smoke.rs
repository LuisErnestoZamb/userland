//! Ring-3 end-to-end consumer for the patched `std` (issue #17).
//!
//! The link gate (issue #11) already proves this fixture *links* into a
//! rooted image; the `smoke-user` std step boots it in QEMU and observes
//! each proof on the serial line, in order:
//!
//! 1. `STD_LINKED_FORMAT_OK` — `format!`/`String`/`fmt::Write`;
//! 2. `STD_LINKED_ALLOC_OK` — `Vec`/`String`/`HashMap` growth through the
//!    mapping-backed `GlobalAlloc` (patch `0005`) and the free path;
//! 3. `STD_LINKED_FS_OK` — a byte-exact write/read round-trip through the
//!    kernel FS. `std::fs` itself has **no** reemplazo backend until D5b
//!    (it dispatches to upstream's `unsupported` arm), so the round-trip
//!    runs on the documented raw `int 0x80` seam and the std call's
//!    fail-closed error is reported beside it (`std_fs_err=1` today);
//! 4. `STD_LINKED_THREAD_OK` — `std::thread::spawn`/`join` with issue #2's
//!    per-thread key values: the child starts on its own zeroed table
//!    (reads `0`, not main's `0xA`), writes `0xB`, and main's value
//!    survives the child's exit — the exact condition that used to abort
//!    `spawn` inside `ThreadInit::init`;
//! 5. `STD_LINKED_EXIT_OK` — every check passed, so the exit status is 0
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
use std::string::String;
use std::vec::Vec;

/// `kernel/src/userland/fs.rs` syscall numbers: this example carries its
/// own copies because `std`'s seam (`sys::reemplazo`) is `pub(crate)` and
/// a consumer must not reach into it.
const NR_FS_OPEN: u64 = 10;
const NR_FS_CLOSE: u64 = 11;
const NR_FS_READ: u64 = 12;
const NR_FS_WRITE: u64 = 13;
const O_RDWR: u64 = 2;
const O_CREAT: u64 = 0x40;
const O_TRUNC: u64 = 0x200;

// One process-global key identity whose *values* live in each thread's
// own table at the kernel-published FS base (issue #2, option (a)).
thread_local! {
    static IDENT: Cell<u64> = const { Cell::new(0) };
}

/// The kernel's `int 0x80` ABI: number in `rax`, arguments in
/// `rdi`/`rsi`/`rdx` — the same register contract `std`'s own seam uses
/// (`sys/reemplazo.rs`, D-23). The kernel validates every argument, so no
/// unchecked pointer ever reaches it as trusted data.
#[inline(always)]
fn syscall3(nr: u64, a1: u64, a2: u64, a3: u64) -> i64 {
    let ret: i64;
    // SAFETY: `int 0x80` is this ABI's entry gate; the kernel restores
    // every general register from the saved frame, `nostack` states the
    // instruction itself touches no stack, and all arguments are copied
    // and validated kernel-side before any buffer is read or written.
    unsafe {
        core::arch::asm!(
            "int 0x80",
            inlateout("rax") nr as i64 => ret,
            in("rdi") a1,
            in("rsi") a2,
            in("rdx") a3,
            options(nostack),
        );
    }
    ret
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

    // 2. alloc — growth through the mapping-backed GlobalAlloc (patch
    //    0005) plus HashMap's fail-closed random keys (patch 0004); the
    //    drops take the munmap path.
    let mut values: Vec<u64> = Vec::new();
    for index in 0..8_192u64 {
        values.push(index * 3);
    }
    let expected_sum = 3 * (8_192u64 * 8_191 / 2);
    must(values.len() == 8_192, "vec length");
    must(values[8_191] == 8_191 * 3, "vec tail element");
    must(values.iter().copied().sum::<u64>() == expected_sum, "vec sum");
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

    // 3. fs — byte-exact write → close → reopen → read round-trip
    //    through the kernel FS, then std::fs's own (fail-closed, D5b)
    //    result recorded beside it.
    let path = b"/STDLINK.TXT";
    let payload = b"std-smoke fs round-trip 42";
    let fd = syscall3(
        NR_FS_OPEN,
        path.as_ptr() as u64,
        path.len() as u64,
        O_RDWR | O_CREAT | O_TRUNC,
    );
    must(fd >= 0, "fs open for create");
    let written = syscall3(NR_FS_WRITE, fd as u64, payload.as_ptr() as u64, payload.len() as u64);
    must(written == payload.len() as i64, "fs write");
    must(syscall3(NR_FS_CLOSE, fd as u64, 0, 0) == 0, "fs close after write");
    let fd = syscall3(NR_FS_OPEN, path.as_ptr() as u64, path.len() as u64, O_RDWR);
    must(fd >= 0, "fs reopen");
    let mut buffer = [0u8; 64];
    let read = syscall3(
        NR_FS_READ,
        fd as u64,
        buffer.as_mut_ptr() as u64,
        buffer.len() as u64,
    );
    must(read == payload.len() as i64, "fs read length");
    must(&buffer[..payload.len()] == payload, "fs read bytes");
    must(syscall3(NR_FS_CLOSE, fd as u64, 0, 0) == 0, "fs close after read");
    let std_fs_err = std::fs::write("/STDLINK-STD.TXT", b"x").is_err();
    println!(
        "STD_LINKED_FS_OK bytes={} std_fs_err={}",
        payload.len(),
        u8::from(std_fs_err)
    );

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
    must(IDENT.with(|value| value.get()) == 0xA, "main key identity survives");
    println!("STD_LINKED_THREAD_OK child={joined:?} main=0xa");

    // 5. exit status — every check above passed, so the status is 0.
    //    `std::process::exit` is the real std path (patch 0008's TLS
    //    destructor walk, then kernel exit syscall 1); the kernel's
    //    `USER_RETURN_OK` is the lane's last marker.
    println!("STD_LINKED_EXIT_OK status=0");
    std::process::exit(0)
}
