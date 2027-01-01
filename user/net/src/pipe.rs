//! S3 acceptance, ring-3 half: a **parent → child pipe flow**.
//!
//! The kernel substrate landed in `67e5de6` (`pipe_create` = 60, the same-fd-
//! number inheritance at spawn commit, EOF on the last writer, `release_pid`
//! closing a dead child's ends). This module is the proof the plan's S3
//! acceptance names — "a ring-3 test that ... pipes its output ... asserted by
//! a new marker in `smoke-user`" — with the environment half of that sentence
//! explicitly deferred: the spawn ABI carries no `envp` yet (`proc_args`
//! reports `envc == 0`), so this slice proves arguments + piped output + exit
//! status and leaves the env to the `std` binary packet.
//!
//! The flow, fail-closed at every step:
//!   1. `pipe_create` mints (read_fd, write_fd). Reading the write end and
//!      writing the read end are refused (`EPERM`); a tagged-but-unminted fd
//!      is refused (`EINVAL`). Those are the negative cases.
//!   2. `spawn("/CHILD.ELF", "pipe\0<write_fd>\0")` stages a second ring-3
//!      process from the same `hello` module (the only image the smoke volume
//!      registers). The kernel makes the child a second owner of both ends;
//!      the fd number is process-independent, so the child writes to the same
//!      write end after parsing it out of `argv`.
//!   3. The parent closes **its** write-end copy right after the spawn — the
//!      only way EOF can ever arrive is if the parent is not itself a writer.
//!   4. The parent reads until `0` (EOF: the child closed its copy and then
//!      terminated, which `release_pid` also covers), compares byte-exactly,
//!      reaps the child and observes its `0` exit status, then closes the read
//!      end and confirms a read on it is `EINVAL` (stale/closed fd).
//!   5. `USER_PIPE_OK`.
//!
//! The marker sits between `USER_NET_OK` and `USER_EVENT_WAITING`, which is
//! exactly where `main` calls it.

use userlib as sys;

use super::{die, expect};

/// `pipe_create` (kernel `pipe::NR_PIPE_CREATE`). Mirrored here, not in
/// `userlib`: `userlib/src/lib.rs` carries another slice's in-flight 48/49
/// edit this session, and committing a wrapper into that file would sweep
/// unrelated work. Fold this one wrapper into `userlib` when that edit lands.
const NR_PIPE_CREATE: u64 = 60;
/// Kernel `pipe::PIPE_FD_TAG`: pipe fds can never alias a console fd or a
/// volume fd (`0x4000_0000 | index`).
const PIPE_FD_TAG: u64 = 0x8000_0000;
/// `pipe_create`'s output record: two little-endian `u64` fds.
const PIPE_FDS_LEN: usize = 16;
/// A tagged fd with a larger number than any pipe gets: it can never resolve, so
/// the kernel must answer `EINVAL`.
const FOREIGN_FD: i64 = (PIPE_FD_TAG | 0x7fff_fffe) as i64;

/// The child's argv[0]; any other spawn into this module is a programming bug.
const CHILD_TAG: &[u8] = b"pipe";
/// The spawnable module name (`kernel/src/userland/spawn.rs::CHILD_IMAGE`); the
/// smoke-user ISO stages this process as the `hello` module, so the child is
/// the same code base under a second PCB.
const IMAGE_PATH: &[u8] = b"/CHILD.ELF";

/// Byte-for-byte payload the child writes and the parent re-reads. It fits in
/// the smallest ring of a pipe (4 KiB) with room to spare.
const PAYLOAD: &[u8] = b"pipe: ring-3 child -> parent, byte-exact\n";
const READ_CAP: usize = 128;
const MAX_POLLS: u32 = 200_000;
const MAX_WAITS: u32 = 10_000;

/// `pipe_create(out: *mut u8, out_len: u64) -> 0` (60). Returns `0` or a
/// negative errno (`EINVAL` for a wrong-sized buffer, `ENOMEM` without
/// memory).
fn pipe_create(out: &mut [u8; PIPE_FDS_LEN]) -> i64 {
    let ret: i64;
    // SAFETY: `int 0x80` enters the kernel through its DPL3 gate. `out` is a
    // live, writable 16-byte stack array, and the kernel validates it against
    // the caller's user VMA before writing. rax is the only output register
    // the gate restores; `nostack` is correct because the CPU switches to the
    // kernel stack on entry and this asm never touches the user stack.
    unsafe {
        core::arch::asm!(
            "int 0x80",
            inlateout("rax") NR_PIPE_CREATE => ret,
            in("rdi") out.as_mut_ptr(),
            in("rsi") out.len(),
            options(nostack),
        );
    }
    ret
}

fn read_fd(record: &[u8; PIPE_FDS_LEN]) -> u64 {
    u64::from_le_bytes([
        record[0], record[1], record[2], record[3], record[4], record[5], record[6], record[7],
    ])
}

fn write_fd(record: &[u8; PIPE_FDS_LEN]) -> u64 {
    u64::from_le_bytes([
        record[8], record[9], record[10], record[11], record[12], record[13], record[14],
        record[15],
    ])
}

/// If this process was spawned as the pipe writer, run the child flow and
/// never return; the boot process (`argc == 0`) falls straight through.
///
/// This must be called **first** in `main`: a child that replayed the parent's
/// proofs would re-emit every earlier marker out of order.
pub fn child_if_spawned() {
    // SAFETY: `ARGV_BASE` is in the last page of this process's mapped, zeroed
    // user stack; the kernel either left it zeroed (never spawned) or wrote the
    // block before publishing the PCB.
    let argc = unsafe { core::ptr::read_volatile(sys::ARGV_BASE as *const u64) };
    if argc == 0 {
        return;
    }
    if !argv_is_child() {
        die(b"spawned with an unknown argv[0]");
    }
    child_flow();
}

/// The address of the argument that the word at `offset` of the argv header names.
/// Only in a process that was spawned.
fn argument(offset: usize) -> usize {
    // SAFETY: as in `child_if_spawned`; the header is four u64.
    let at = unsafe { core::ptr::read_volatile((sys::ARGV_BASE + offset) as *const u64) };
    if at == 0 {
        die(b"spawned without an argument");
    }
    at as usize
}

fn argv_is_child() -> bool {
    let mut at = argument(sys::ARGV_FIRST_OFF);
    for want in CHILD_TAG {
        // SAFETY: bounded read inside the mapped argv block; the kernel
        // NUL-terminated the string after exactly these bytes.
        if unsafe { core::ptr::read_volatile(at as *const u8) } != *want {
            return false;
        }
        at += 1;
    }
    // SAFETY: the fifth byte is the terminator written by `write_argv`.
    unsafe { core::ptr::read_volatile(at as *const u8) == 0 }
}

/// Parse the decimal fd at `argv[1]`. A non-digit or an empty string is a
/// hard failure, never a silent zero.
fn parse_child_fd() -> u64 {
    let mut value: u64 = 0;
    let mut digits = 0usize;
    let mut at = argument(sys::ARGV_SECOND_OFF);
    loop {
        // SAFETY: the kernel wrote this string, with a NUL after it, in the
        // mapped stack, and the loop ends at that NUL.
        let byte = unsafe { core::ptr::read_volatile(at as *const u8) };
        if byte == 0 {
            break;
        }
        if !byte.is_ascii_digit() {
            die(b"child fd is not decimal");
        }
        value = value
            .checked_mul(10)
            .and_then(|n| n.checked_add(u64::from(byte - b'0')))
            .unwrap_or_else(|| die(b"child fd overflows"));
        digits += 1;
        at += 1;
        if digits > 20 {
            die(b"child fd too long");
        }
    }
    if digits == 0 || value < PIPE_FD_TAG {
        die(b"child fd is not a pipe end");
    }
    value
}

/// The child branch: write the payload to the inherited end, close **its**
/// copy (this is what lets the parent see EOF), then hand control back with
/// the bounded `Kill(0)` + `Yield` exit path the hito-6 child uses.
fn child_flow() -> ! {
    let fd = parse_child_fd();
    let mut written = 0usize;
    let mut polls = 0u32;
    while written < PAYLOAD.len() {
        let n = sys::fs_write(fd as i64, &PAYLOAD[written..]);
        if n > 0 {
            written += n as usize;
            continue;
        }
        // Even the smallest ring (4 KiB) never fills on this payload; a refusal
        // or a stall is a real failure, not a retry.
        if n == sys::EAGAIN && polls < MAX_POLLS {
            polls += 1;
            let _ = sys::yield_now();
            continue;
        }
        die(b"child pipe write");
    }
    expect(sys::fs_close(fd as i64) == 0, b"child close write end");
    expect(sys::kill(0) == 0, b"child Kill(0)");
    let _ = sys::yield_now();
    loop {
        core::hint::spin_loop();
    }
}

/// The parent flow. Returns after emitting `USER_PIPE_OK`.
pub fn prove() {
    let mut record = [0u8; PIPE_FDS_LEN];
    expect(pipe_create(&mut record) == 0, b"pipe_create");
    let read_end = read_fd(&record);
    let write_end = write_fd(&record);
    expect(
        read_end != write_end && read_end >= PIPE_FD_TAG && write_end >= PIPE_FD_TAG,
        b"pipe_create record",
    );

    // (1) Negative cases, before any child exists: the wrong end of a live
    // pipe is refused with EPERM, and a tagged fd this kernel never minted is
    // EINVAL. Both fail closed instead of reaching another descriptor.
    let mut probe = [0u8; 4];
    expect(
        sys::fs_read(write_end as i64, &mut probe) == sys::EPERM,
        b"read on the write end",
    );
    expect(
        sys::fs_write(read_end as i64, b"x") == sys::EPERM,
        b"write on the read end",
    );
    expect(
        sys::fs_read(FOREIGN_FD, &mut probe) == sys::EINVAL,
        b"foreign pipe fd accepted",
    );

    // (2) Spawn the writer with the fd number in argv, then drop the parent's
    // own write-end copy. If this close were missing, the parent would always
    // be a live writer and the EOF below could never arrive.
    expect(
        sys::spawn(b"/NO-SUCH.ELF", CHILD_TAG) == sys::EINVAL,
        b"unknown image spawned",
    );
    let (blob, argv_len) = child_argv(write_end);
    let pid = sys::spawn(IMAGE_PATH, &blob[..argv_len]);
    expect(pid > 0, b"spawn pipe child");
    expect(
        sys::fs_close(write_end as i64) == 0,
        b"parent close write end",
    );

    // (3) Read until EOF, yielding on EAGAIN. The child is the last writer
    // once its copy closes, so this loop always terminates; the poll cap is a
    // hang guard, not the primary bound.
    let mut buf = [0u8; READ_CAP];
    let mut total = 0usize;
    let mut polls = 0u32;
    loop {
        match sys::fs_read(read_end as i64, &mut buf[total..]) {
            n if n > 0 => total += n as usize,
            0 => break, // EOF: no write-end owner remains
            sys::EAGAIN => {
                expect(polls < MAX_POLLS, b"pipe read spun without EOF");
                polls += 1;
                let _ = sys::yield_now();
            }
            _ => die(b"pipe read refused"),
        }
        expect(total <= READ_CAP, b"pipe read overflowed its buffer");
    }
    expect(total == PAYLOAD.len(), b"pipe payload length");
    expect(buf[..total] == PAYLOAD[..], b"pipe payload bytes differ");

    // (4) EOF is sticky while the read end is open, and a second full read
    // must not invent bytes.
    expect(
        sys::fs_read(read_end as i64, &mut probe) == 0,
        b"EOF did not repeat",
    );

    // (5) The child's exit status is observable exactly like the hito-6 child
    // (`Kill(0)` → 0), and a reaped pid is no longer waitable.
    expect(wait_blocking(pid as u32) == 0, b"child exit status");
    expect(
        sys::waitpid(pid as u32, 0) == sys::EINVAL,
        b"reaped child still waitable",
    );

    // (6) A closed fd never aliases a live one: the last negative case.
    expect(
        sys::fs_close(read_end as i64) == 0,
        b"parent close read end",
    );
    expect(
        sys::fs_read(read_end as i64, &mut probe) == sys::EINVAL,
        b"closed pipe fd accepted",
    );

    sys::write_str("USER_PIPE_OK\n");
}

/// Build `"pipe\0<decimal fd>\0"` in a fixed stack buffer and return it with
/// its **exact** length. The length matters: the kernel counts one argument
/// per NUL byte, so a padded blob would report an argument for each byte of
/// padding (a u64 is at most 20 digits).
fn child_argv(fd: u64) -> ([u8; 32], usize) {
    let mut blob = [0u8; 32];
    blob[..5].copy_from_slice(b"pipe\0");
    let mut digits = [0u8; 20];
    let mut at = digits.len();
    let mut value = fd;
    if value == 0 {
        at -= 1;
        digits[at] = b'0';
    }
    while value > 0 {
        at -= 1;
        digits[at] = b'0' + (value % 10) as u8;
        value /= 10;
    }
    let count = digits.len() - at;
    blob[5..5 + count].copy_from_slice(&digits[at..]);
    // `"pipe\0"` (5) + digits + the terminating NUL the kernel requires.
    (blob, 5 + count + 1)
}

fn wait_blocking(pid: u32) -> i64 {
    let mut spins: u32 = 0;
    loop {
        let ret = sys::waitpid(pid, 0);
        if ret != sys::EBUSY {
            return ret;
        }
        if spins >= MAX_WAITS {
            return sys::EBUSY;
        }
        spins = spins.saturating_add(1);
        let _ = sys::yield_now();
    }
}
