//! Minimal `no_std` user-space syscall library — no libc, no dependencies
//! beyond `core`.
//!
//! Every call is a single `int 0x80` against the kernel's DPL3 IDT gate
//! (vector 128). SysV argument registers `rdi, rsi, rdx, r10, r8, r9` carry
//! up to six arguments; `rax` carries the number in and the i64 result out.
//! A negative result is an errno (see the `E*` constants).
//!
//! The kernel-side ABI and its pointer-validation rules live in
//! `docs/syscall-abi.md`. `user/hello/src/sys.rs` may inline the same raw
//! wrapper instead of depending on this crate — the numbers and errnos
//! below are the shared source of truth.

#![no_std]
// `forbid` cannot be scoped down, so we `deny` crate-wide and `allow` only
// inside `arch`, which holds the one `unsafe` asm wrapper (each use has a
// `// SAFETY:` comment). No other unsafe code exists in this crate.
#![deny(unsafe_code)]
#![deny(unsafe_op_in_unsafe_fn)]

/// ABI version for the kernel↔userland boundary (D-56, packet 48).
/// Must equal the kernel's `userland::ABI_VERSION` and `mmpolicy::ABI_VERSION`;
/// pinned by the `xtask` abi guard. Bumped only by a ratified D-15 amendment.
pub const ABI_VERSION: u32 = 1;

// --- Stable syscall numbers (mirror kernel/src/userland/syscall.rs) ------
pub const NR_WRITE: u64 = 0;
pub const NR_EXIT: u64 = 1;
pub const NR_YIELD: u64 = 2;
pub const NR_TIME: u64 = 3;
// Hito 3 — console + VGA service (mirrors kernel/src/userland/console.rs).
pub const NR_READ: u64 = 4;
/// `key_read() -> i64` — one raw key event (see [`key_read`]).
pub const NR_KEY_READ: u64 = 30;
pub const NR_VGA_DIMS: u64 = 5;
pub const NR_VGA_PUT_CELL: u64 = 6;
pub const NR_VGA_CLEAR: u64 = 7;
pub const NR_VGA_FLUSH: u64 = 8;
pub const NR_VGA_PEEK: u64 = 9;
// Hito 4 — filesystem service (mirrors kernel/src/userland/fs.rs).
pub const NR_OPEN: u64 = 10;
pub const NR_CLOSE: u64 = 11;
pub const NR_FS_READ: u64 = 12;
pub const NR_FS_WRITE: u64 = 13;
pub const NR_STAT: u64 = 14;
pub const NR_READDIR: u64 = 15;
// Hito 5 — network service (mirrors kernel/src/userland/net.rs).
pub const NR_DNS_RESOLVE: u64 = 16;
// Client-mode socket operations (numbers 17-20, unchanged)
pub const NR_SOCK_CONNECT: u64 = 17;
pub const NR_SOCK_SEND: u64 = 18;
pub const NR_SOCK_RECV: u64 = 19;
pub const NR_SOCK_CLOSE: u64 = 20;
pub const NR_TLS_UPGRADE: u64 = 21;
// Persistent bring-up log (mirrors kernel/src/userland/log.rs).
pub const NR_LOG_WRITE: u64 = 28;
pub const NR_LOG_READ: u64 = 29;
// ALLOC_P0 — anonymous, page-backed user allocations (mirrors
// kernel/src/userland/mm.rs). These deliberately small interfaces are not
// Linux mmap: the kernel chooses the address and mappings are always RW.
pub const NR_MMAP: u64 = 31;
pub const NR_MUNMAP: u64 = 32;
// UAL-4b — kernel-owned shared pixel surfaces (mirrors
// kernel/src/userland/gfx_surface.rs).
pub const NR_GFX_SURFACE_CREATE: u64 = 33;
pub const NR_GFX_SURFACE_MAP: u64 = 34;
pub const NR_GFX_SURFACE_READ: u64 = 35;
pub const NR_GFX_SURFACE_UNMAP: u64 = 36;
/// `gfx_framebuffer_size() -> (width << 32) | height` (79).
/// Returns ENOENT if no real framebuffer is active.
pub const NR_GFX_FRAMEBUFFER_SIZE: u64 = 79;
// UAL-5 — ring-3 windows over the native compositor (mirrors
// kernel/src/userland/gfx_window.rs).
pub const NR_GFX_WINDOW_CREATE: u64 = 37;
pub const NR_GFX_WINDOW_PRESENT: u64 = 38;
pub const NR_GFX_WINDOW_DESTROY: u64 = 39;
// UAL-6 — exclusive ring-3 keyboard/mouse events (mirrors
// kernel/src/userland/gfx_event.rs).
pub const NR_GFX_EVENT_READ: u64 = 40;
pub const NR_GFX_WAIT_EVENT: u64 = 41;
// D5a + UAL-7 — monotonic/realtime clocks and absolute-deadline sleep.
pub const NR_CLOCK_MONOTONIC: u64 = 42;
pub const NR_CLOCK_REALTIME: u64 = 43;
pub const NR_CLOCK_SLEEP: u64 = 44;
// D5b — kernel entropy, file positioning/length, argv, and aligned mappings.
pub const NR_RANDOM_BYTES: u64 = 45;
pub const NR_SEEK: u64 = 46;
pub const NR_TRUNCATE: u64 = 47;
pub const NR_FS_UNLINK: u64 = 48;
pub const NR_FS_RENAME: u64 = 49;
pub const NR_PROC_ARGS: u64 = 50;
pub const NR_MEM_MAP_ALIGNED: u64 = 51;
// D6 + UAL-8 — preemptive threads, per-context TLS, and futex parking.
pub const NR_THREAD_CREATE: u64 = 52;
pub const NR_THREAD_JOIN: u64 = 53;
pub const NR_THREAD_EXIT: u64 = 54;
pub const NR_TLS_SET: u64 = 55;
pub const NR_FUTEX_WAIT: u64 = 56;
pub const NR_FUTEX_WAKE: u64 = 57;
// D7 — reap any exited child and create an anonymous pipe.
pub const NR_WAIT_ANY: u64 = 59;
pub const NR_PIPE_CREATE: u64 = 60;
/// Fixed size of one ring-3 keyboard/mouse event record.
pub const EVENT_RECORD_LEN: usize = 16;
// Socket syscalls for server mode (ABI 67–73, renumbered to avoid spawn_path 61).
/// `sock_bind(handle, ip, port) -> 0` (67).
pub const NR_SOCK_BIND: u64 = 67;
/// `sock_listen(handle, backlog) -> 0` (68).
pub const NR_SOCK_LISTEN: u64 = 68;
/// `sock_accept(handle) -> fd` (69) — a new handle for each connection.
pub const NR_SOCK_ACCEPT: u64 = 69;
/// `sock_send2(fd, buf, len) -> bytes` (70) — server-mode send.
pub const NR_SOCK_SEND2: u64 = 70;
/// `sock_recv2(fd, buf, len) -> bytes | EAGAIN` (71) — server-mode recv.
pub const NR_SOCK_RECV2: u64 = 71;
/// `sock_close2(fd) -> 0` (72) — server-mode close.
pub const NR_SOCK_CLOSE2: u64 = 72;
/// `sock_open() -> fd` (73) — make a listener (the handle to pass to
/// `sock_bind`). A process can have several.
pub const NR_SOCK_OPEN: u64 = 73;
/// `clip_set(buf, len) -> 0` (74) — replace the global clipboard selection.
/// Any process may call it (operator decision, issue #14): no owner, no EPERM.
pub const NR_CLIP_SET: u64 = 74;
/// `clip_get(buf, len) -> bytes` (75) — copy the selection out; a too-small
/// buffer is `EINVAL` and is left untouched.
pub const NR_CLIP_GET: u64 = 75;
/// `clip_clear() -> 0` (76) — empty the selection.
pub const NR_CLIP_CLEAR: u64 = 76;
/// `sshd_keys(out, len) -> bytes` (77) — copy the boot's staged sshd key block
/// (`host_seed ‖ authorized ed25519 public key`, exactly 64 bytes) into `out`.
/// One-shot, and only for the PID the `sshd3` boot spawned: every other
/// caller, and a boot that staged no keys, get `EPERM`.
pub const NR_SSHD_KEYS: u64 = 77;
/// `sshd_exec(cmd, cmd_len, out, out_len, conn) -> (status << 32) | bytes` (80) — run
/// one remote command in the kernel. Only for the spawned ring-3 sshd.
pub const NR_SSHD_EXEC: u64 = 80;
/// Exact output buffer length `sshd_exec` requires (must match kernel).
pub const SSHD_EXEC_OUT_CAP: usize = 4096;
/// `driver_info(out: *mut u8, len: u64, count_out: *mut u64) -> i64` (78) —
/// copy the kernel's detected driver table into `out`. Returns the number of
/// bytes written, or a negative errno. `count_out` receives the number of
/// entries. Each entry is 80 bytes.
pub const NR_DRIVER_INFO: u64 = 78;
/// `app_list(out: *mut u8, len: u64) -> bytes` (81): the programs in the
/// store, one `<NAME>\n` line each (see [`app_list`]).
pub const NR_APP_LIST: u64 = 81;
/// `driver_work(out: *mut u8, len: u64) -> bytes` (82): see [`driver_work`].
pub const NR_DRIVER_WORK: u64 = 82;
/// `driver_answer(location: u64, build: u64, yes: u64) -> 0` (83): see
/// [`driver_answer`].
pub const NR_DRIVER_ANSWER: u64 = 83;
/// `steplog_read(out: *mut u8, len: u64) -> bytes` (84): see [`steplog_read`].
pub const NR_STEPLOG_READ: u64 = 84;
/// `driver_retry() -> 0` (85): see [`driver_retry`].
pub const NR_DRIVER_RETRY: u64 = 85;
/// `power_off()` (86): see [`power_off`].
pub const NR_POWER_OFF: u64 = 86;
/// `sshd_state(op: u64, out: u64) -> state | 0` (87): see [`sshd_state`].
pub const NR_SSHD_STATE: u64 = 87;
/// `kernel_log_read(seq: u64, buf: *mut u8, len: u64) -> bytes` (88): see
/// [`kernel_log_read`].
pub const NR_KERNEL_LOG_READ: u64 = 88;
/// `fs_grant(pid: u64, root: *const u8, root_len: u64) -> 0` (89): see
/// [`fs_grant`].
pub const NR_FS_GRANT: u64 = 89;
/// `fs_revoke(pid: u64, root: *const u8, root_len: u64) -> 0` (90): see
/// [`fs_revoke`].
pub const NR_FS_REVOKE: u64 = 90;
/// `fs_mkdir(path: *const u8, path_len: u64) -> 0` (91): see [`fs_mkdir`].
pub const NR_FS_MKDIR: u64 = 91;
/// `fs_rmdir(path: *const u8, path_len: u64) -> 0` (92): see [`fs_rmdir`].
pub const NR_FS_RMDIR: u64 = 92;
/// `thread_detach(tid: u32) -> 0` (93): see [`thread_detach`].
pub const NR_THREAD_DETACH: u64 = 93;
/// Size of one driver info entry in bytes (must match kernel).
pub const DRIVER_INFO_ENTRY_SIZE: usize = 80;
// Hito 6 — process creation and IPC (mirrors kernel/src/userland/spawn.rs
// and kernel/src/userland/ipc.rs).
/// `Spawn(path: *const u8, path_len: u64, argv: *const u8, argv_len: u64) -> pid`
pub const NR_SPAWN: u64 = 22;
/// `SpawnPath(path: *const u8, path_len: u64, argv: *const u8, argv_len: u64) -> pid`
pub const NR_SPAWN_PATH: u64 = 61;
/// `SpawnStdio(path: *const u8, path_len: u64, argv: *const u8, argv_len: u64,
/// stdio: *const u8, stdio_len: u64) -> pid` (94): see [`spawn_with_stdio`].
pub const NR_SPAWN_STDIO: u64 = 94;
/// `Waitpid(pid: u32, opts: u64) -> exit_code`
pub const NR_WAITPID: u64 = 23;
/// `Kill(pid: u32) -> i64` (`pid == 0` means self)
pub const NR_KILL: u64 = 24;
/// `IpcSend(handle: u64, buf: *const u8, len: u64) -> i64`
pub const NR_IPC_SEND: u64 = 25;
/// `IpcRecv(buf: *mut u8, len: u64) -> i64`
pub const NR_IPC_RECV: u64 = 26;
/// `IpcClose() -> i64`
pub const NR_IPC_CLOSE: u64 = 27;

// --- Hito 4: open flags and wire layouts ---------------------------------
/// Read-only access (the default).
pub const O_RDONLY: u64 = 0;
/// Write-only access.
pub const O_WRONLY: u64 = 1;
/// Read/write access.
pub const O_RDWR: u64 = 2;
/// Create the file when it does not exist.
pub const O_CREAT: u64 = 0x40;
/// With [`O_CREAT`]: [`EEXIST`] when the name is taken, so the file is new.
pub const O_EXCL: u64 = 0x80;
/// Truncate an existing file on open.
pub const O_TRUNC: u64 = 0x200;
/// Start every write at end of file.
pub const O_APPEND: u64 = 0x400;

/// Seek relative to the start of the file.
pub const SEEK_SET: u64 = 0;
/// Seek relative to the descriptor's current offset.
pub const SEEK_CUR: u64 = 1;
/// Seek relative to the current end of file.
pub const SEEK_END: u64 = 2;
/// The only flag value currently accepted by [`mem_map_aligned`].
pub const MEM_MAP_DEFAULT: u64 = 0;
/// Where the kernel puts what a program was started with: the very top of its
/// stack, whose size is not the same in every process (kernel `spawn::ARGV_BASE`).
/// Four `u64`: `argc`, the addresses of the first two arguments (0 without a second
/// one), and the parent's pid. All are 0 in a process that nobody spawned.
pub const ARGV_BASE: usize = 0x0000_0080_3fff_ffe0;
/// Where the address of `argv[0]` is, from [`ARGV_BASE`].
pub const ARGV_FIRST_OFF: usize = 0x8;
/// Where the address of `argv[1]` is.
pub const ARGV_SECOND_OFF: usize = 0x10;
/// Where the parent's pid is.
pub const ARGV_PARENT_OFF: usize = 0x18;
/// Enough for the `proc_args` record of a program with a few short arguments.
/// The kernel refuses a buffer that is too small; 64 KiB hold any record.
pub const PROC_ARGS_RECORD_CAP: usize = 256;
/// Serialized size of `pipe_create`'s read-fd/write-fd pair.
pub const PIPE_FDS_LEN: usize = 16;
/// Every pipe descriptor has this bit.
pub const PIPE_FD_TAG: u64 = 0x8000_0000;
/// Every descriptor of [`open`] is this and a number below `1 << 28`.
pub const FILE_FD_TAG: u64 = 0x4000_0000;
/// Size of the map that `spawn_stdio` (94) takes: one `u64` for 0, 1 and 2.
pub const STDIO_MAP_LEN: usize = 24;

/// `Stat` record size: `size: u64 LE`, `kind: u8` (0 file / 1 dir),
/// `flags: u8`, six reserved bytes.
pub const STAT_LEN: usize = 16;
/// `kind` of a directory.
pub const KIND_DIR: u8 = 1;
/// `flags` bit: the file is only in memory and is lost when the machine goes
/// off.
pub const STAT_TEMPORARY: u8 = 1;
/// `Readdir` record size: `kind: u8`, `name_len: u8`, 62 name bytes.
pub const DIRENT_LEN: usize = 64;
/// Number of name bytes in one `Readdir` record.
pub const DIRENT_NAME: usize = DIRENT_LEN - 2;

// --- Errnos (mirror kernel/src/userland/syscall.rs) ----------------------
pub const EINVAL: i64 = -1;
pub const EFAULT: i64 = -2;
/// The disk did not take what the call wanted to keep, or could not be read.
pub const EIO: i64 = -5;
/// The program is larger than the kernel accepts.
pub const E2BIG: i64 = -7;
/// The program is not a valid ELF.
pub const ENOEXEC: i64 = -8;
pub const ENOMEM: i64 = -12;
pub const EPERM: i64 = -13;
/// `gfx_framebuffer_size` found no real framebuffer is active, `spawn_path`
/// found no such program, or `open`, `fs_unlink`, `fs_rename`, `fs_mkdir` or
/// `fs_rmdir` no such file or parent directory.
pub const ENOENT: i64 = -14;
/// The name is taken ([`O_EXCL`], [`fs_mkdir`]).
pub const EEXIST: i64 = -17;
/// A file is where a directory must be ([`fs_mkdir`], [`fs_rmdir`]).
pub const ENOTDIR: i64 = -20;
/// The file cannot hold what [`fs_write`] has, or the volume a new file or
/// directory ([`fs_open`], [`fs_mkdir`]); nothing was written or made.
pub const ENOSPC: i64 = -28;
/// The directory has something in it ([`fs_rmdir`]).
pub const ENOTEMPTY: i64 = -39;
pub const ENOSYS: i64 = -38;
/// `SockRecv` had no data ready: call `yield_now` and retry (hito 5). From
/// `spawn_path`: too many processes are running.
pub const EAGAIN: i64 = -11;
/// `Waitpid` found the named child still alive: poll again later — the
/// kernel never blocks, so call [`yield_now`] and retry. The value is
/// Linux's `EBUSY`, deliberately *not* the unified `EAGAIN` (`-11`, the
/// network's "no data ready"): the number is frozen because changing it
/// would silently change every live `Waitpid` caller (see
/// `kernel/src/userland/spawn.rs`). From [`fs_rmdir`]: a process has the
/// directory open.
pub const EBUSY: i64 = -16;

/// Write `s` to stdout (fd 1). Returns the byte count, or a negative errno.
#[inline]
pub fn write_str(s: &str) -> i64 {
    write(1, s.as_bytes())
}

/// Write `bytes` to `fd` (1 = stdout, 2 = stderr). Returns the byte count,
/// or a negative errno. The kernel refuses non-UTF-8 payloads today.
#[inline]
pub fn write(fd: u64, bytes: &[u8]) -> i64 {
    write_raw(fd, bytes.as_ptr(), bytes.len())
}

/// Raw-address form of [`write`]. The pointer is passed as an integer and is
/// never dereferenced by userlib; the kernel validates the complete range and
/// returns an errno for a stale or unmapped address. This is useful for proving
/// fail-closed pointer handling without constructing an invalid Rust slice.
#[inline]
pub fn write_raw(fd: u64, buf: *const u8, len: usize) -> i64 {
    arch::syscall3(NR_WRITE, fd, buf as u64, len as u64)
}

/// Terminate the current process. The kernel hook never returns; if no
/// scheduler is installed, the kernel prints and halts.
#[inline]
pub fn exit(code: i32) -> ! {
    let _ = arch::syscall1(NR_EXIT, code as u64);
    // Defensive: a buggy kernel must not hand control back into user code
    // after an `exit`. Spin (never `hlt` — IF may be clear in user mode).
    loop {
        core::hint::spin_loop();
    }
}

/// Cooperative yield, returning `0`. If no peer is runnable, the kernel may
/// idle until the next PIT tick (≤10 ms) instead of returning immediately.
///
/// `yield` is a Rust keyword, so the canonical name is the raw identifier
/// `r#yield`; `yield_now` is a convenience alias.
#[inline]
pub fn r#yield() -> i64 {
    arch::syscall0(NR_YIELD)
}

/// Alias for [`r#yield`].
#[inline]
pub fn yield_now() -> i64 {
    r#yield()
}

/// Milliseconds since boot, or a negative errno.
#[inline]
pub fn time() -> i64 {
    arch::syscall0(NR_TIME)
}

/// Nanoseconds since boot from the same monotonic base used by
/// [`clock_sleep_until`]. The PIT gives nanosecond units at 10 ms resolution.
#[inline]
pub fn clock_monotonic_ns() -> i64 {
    arch::syscall0(NR_CLOCK_MONOTONIC)
}

/// Unix epoch nanoseconds from the CMOS RTC, with a zero fractional part.
/// Returns `EINVAL` when the RTC is unavailable or the epoch overflows `i64`.
#[inline]
pub fn clock_realtime_ns() -> i64 {
    arch::syscall0(NR_CLOCK_REALTIME)
}

/// Park until an absolute [`clock_monotonic_ns`] deadline. Past deadlines
/// return immediately; negative deadlines and deadlines over 60 seconds ahead
/// return `EINVAL`. The bounded wait runs in the kernel without scheduling a
/// peer and halts between PIT ticks rather than busy-polling.
#[inline]
pub fn clock_sleep_until(deadline_ns: i64) -> i64 {
    arch::syscall1(NR_CLOCK_SLEEP, deadline_ns as u64)
}

/// Fill `buf` from the kernel's seeded ChaCha12 CSPRNG. Returns the byte count
/// or a negative errno. Entropy is best-effort boot/network jitter: the target
/// Core2 Duo has no RDRAND/RDSEED. An empty buffer succeeds without a pointer
/// access; requests over 64 KiB return [`EINVAL`].
#[inline]
pub fn random_bytes(buf: &mut [u8]) -> i64 {
    arch::syscall2(NR_RANDOM_BYTES, buf.as_mut_ptr() as u64, buf.len() as u64)
}

// --- Hito 3: console + VGA service ---------------------------------------

/// Read one line from the console into `buf`. Returns the byte count, `0`
/// when no complete line is waiting (non-blocking — `yield_now` and retry),
/// or a negative errno. `fd` must be `0` (stdin).
#[inline]
pub fn read(fd: u64, buf: &mut [u8]) -> i64 {
    arch::syscall3(NR_READ, fd, buf.as_mut_ptr() as u64, buf.len() as u64)
}

// --- Raw key events (full-screen program input) ----------------------------

/// `key_read()` returns `0` when no key is waiting.
pub const KEY_NONE: i64 = 0;
/// ASCII control codes carried as themselves.
pub const KEY_ENTER: i64 = 0x0D;
pub const KEY_BACKSPACE: i64 = 0x08;
pub const KEY_TAB: i64 = 0x09;
pub const KEY_ESC: i64 = 0x1B;
pub const KEY_DELETE: i64 = 0x7F;
/// Extended keys start at `0x80` (Up) and follow the kernel's
/// `keyboard::Key` order: Up, Down, Left, Right, Home, End, PageUp,
/// PageDown.
pub const KEY_UP: i64 = 0x80;
pub const KEY_DOWN: i64 = 0x81;
pub const KEY_LEFT: i64 = 0x82;
pub const KEY_RIGHT: i64 = 0x83;
pub const KEY_HOME: i64 = 0x84;
pub const KEY_END: i64 = 0x85;
pub const KEY_PGUP: i64 = 0x86;
pub const KEY_PGDN: i64 = 0x87;
/// The same eight keys with Shift held, in the same order.
pub const KEY_SELECT_UP: i64 = 0x88;
pub const KEY_SELECT_DOWN: i64 = 0x89;
pub const KEY_SELECT_LEFT: i64 = 0x8A;
pub const KEY_SELECT_RIGHT: i64 = 0x8B;
pub const KEY_SELECT_HOME: i64 = 0x8C;
pub const KEY_SELECT_END: i64 = 0x8D;
pub const KEY_SELECT_PGUP: i64 = 0x8E;
pub const KEY_SELECT_PGDN: i64 = 0x8F;
/// A letter with Ctrl held is its control code, 1 for A to 26 for Z.
pub const KEY_CTRL_A: i64 = 0x01;
pub const KEY_CTRL_C: i64 = 0x03;
pub const KEY_CTRL_L: i64 = 0x0C;
pub const KEY_CTRL_R: i64 = 0x12;
pub const KEY_CTRL_V: i64 = 0x16;
pub const KEY_CTRL_X: i64 = 0x18;

/// Poll one raw key event: `1..=0x7F` the ASCII byte, `0x80..=0x8F` an
/// extended key, `KEY_NONE` (0) when nothing is waiting — call
/// [`yield_now`] and retry. No echo, no line discipline: the caller
/// owns the screen (an exclusive console owner by the VGA claim).
#[inline]
pub fn key_read() -> i64 {
    arch::syscall0(NR_KEY_READ)
}

/// Geometry of the kernel's VGA text console. `None` when the mirror is
/// off or the syscall failed. Encoded as `cols | rows << 16` on the wire.
#[inline]
pub fn console_dims() -> Option<(u16, u16)> {
    let packed = arch::syscall0(NR_VGA_DIMS);
    if packed < 0 {
        None
    } else {
        let packed = packed as u64;
        Some((packed as u16, (packed >> 16) as u16))
    }
}

/// Stage one raw text cell in the kernel's off-screen buffer. No hardware
/// write until [`vga_flush`]. `attr` is the VGA attribute byte
/// (`fg | bg << 4`). Returns `0` on success, a negative errno otherwise.
#[inline]
pub fn vga_put_cell(x: u16, y: u16, glyph: u8, attr: u8) -> i64 {
    arch::syscall4(
        NR_VGA_PUT_CELL,
        x as u64,
        y as u64,
        glyph as u64,
        attr as u64,
    )
}

/// Blank the kernel's staged cell buffer (no hardware write).
#[inline]
pub fn vga_clear() -> i64 {
    arch::syscall0(NR_VGA_CLEAR)
}

/// Diff the staged cells against `0xb8000` and write only what changed.
#[inline]
pub fn vga_flush() -> i64 {
    arch::syscall0(NR_VGA_FLUSH)
}

/// Read one raw cell back from the hardware text buffer, or `None` when
/// the mirror is off or the coordinates are out of range.
#[inline]
pub fn vga_peek(x: u16, y: u16) -> Option<(u8, u8)> {
    let packed = arch::syscall2(NR_VGA_PEEK, x as u64, y as u64);
    if packed < 0 {
        None
    } else {
        let packed = packed as u64;
        Some((packed as u8, (packed >> 8) as u8))
    }
}

// --- Persistent bring-up log ---------------------------------------------

/// Append a short ASCII line to the on-disk bring-up log. `0` on success,
/// negative errno when the log was not provisioned or the argument is
/// invalid. Payloads longer than 112 bytes are rejected, not truncated.
#[inline]
pub fn log_write(bytes: &[u8]) -> i64 {
    arch::syscall2(NR_LOG_WRITE, bytes.as_ptr() as u64, bytes.len() as u64)
}

/// Read one 512-byte log record by index. `0`/positive on success,
/// negative errno when unavailable. `buf` must be exactly 512 bytes.
#[inline]
pub fn log_read(seq: u32, buf: &mut [u8; 512]) -> i64 {
    arch::syscall3(NR_LOG_READ, seq as u64, buf.as_mut_ptr() as u64, 512)
}

// --- Hito 4: filesystem syscalls -----------------------------------------

/// Open a volume path. `path` must be absolute, ≤256 bytes and free of
/// `.`/`..`; the kernel returns an opaque fd (negative = errno). With [`O_CREAT`],
/// [`ENOSPC`] when the volume has no place for a new file.
#[inline]
pub fn fs_open(path: &[u8], flags: u64) -> i64 {
    arch::syscall3(NR_OPEN, path.as_ptr() as u64, path.len() as u64, flags)
}

/// Close an opaque volume fd. `0` on success, negative errno otherwise.
#[inline]
pub fn fs_close(fd: i64) -> i64 {
    arch::syscall1(NR_CLOSE, fd as u64)
}

/// Read from an opaque volume fd into `buf`. Byte count or negative errno.
#[inline]
pub fn fs_read(fd: i64, buf: &mut [u8]) -> i64 {
    arch::syscall3(
        NR_FS_READ,
        fd as u64,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
    )
}

/// Write `buf` to an opaque volume fd. Byte count or negative errno.
#[inline]
pub fn fs_write(fd: i64, buf: &[u8]) -> i64 {
    arch::syscall3(
        NR_FS_WRITE,
        fd as u64,
        buf.as_ptr() as u64,
        buf.len() as u64,
    )
}

/// Fill `out` (≥[`STAT_LEN`] bytes) with the fd's stat record. Returns the
/// record length or a negative errno.
#[inline]
pub fn fs_stat(fd: i64, out: &mut [u8]) -> i64 {
    arch::syscall3(
        NR_STAT,
        fd as u64,
        out.as_mut_ptr() as u64,
        out.len() as u64,
    )
}

/// Fill `out` with whole [`DIRENT_LEN`] records for a directory fd, as many as
/// fit. Returns bytes written (a multiple of [`DIRENT_LEN`]) or an errno.
/// `cursor` is 0 for the first call and otherwise what the call before left
/// there; its value means nothing else. Call again until the answer is 0, which
/// is the end of the directory and never a buffer that is too small (`EINVAL`).
#[inline]
pub fn fs_readdir(fd: i64, out: &mut [u8], cursor: &mut u64) -> i64 {
    arch::syscall4(
        NR_READDIR,
        fd as u64,
        out.as_mut_ptr() as u64,
        out.len() as u64,
        core::ptr::from_mut(cursor) as u64,
    )
}

/// Move a volume descriptor's offset. `whence` is [`SEEK_SET`], [`SEEK_CUR`],
/// or [`SEEK_END`]. Returns the new offset, bounded to `0..=32768`, or `EINVAL`
/// for an invalid descriptor, overflow, negative result, or invalid whence.
#[inline]
pub fn fs_seek(fd: i64, offset: i64, whence: u64) -> i64 {
    arch::syscall3(NR_SEEK, fd as u64, offset as u64, whence)
}

/// Set a writable regular file's length, up to the 32768-byte volume-slot cap.
/// Growth reads as zeros and shrinking discards the tail. The descriptor's
/// offset is unchanged. Returns `0`, `EINVAL`, or `EPERM` (read-only fd or a
/// non-regular file).
#[inline]
pub fn fs_truncate(fd: i64, len: u64) -> i64 {
    arch::syscall2(NR_TRUNCATE, fd as u64, len)
}

/// Remove a regular file. The kernel refuses directories and files that still
/// have any open descriptor with `EPERM`, rather than recycling their slot.
#[inline]
pub fn fs_unlink(path: &[u8]) -> i64 {
    arch::syscall2(NR_FS_UNLINK, path.as_ptr() as u64, path.len() as u64)
}

/// Create an empty directory. Its parent must exist ([`ENOENT`]) and the name be
/// free ([`EEXIST`]). [`ENOSPC`] when the volume is full, [`EPERM`] when the program
/// may not use the path.
#[inline]
pub fn fs_mkdir(path: &[u8]) -> i64 {
    arch::syscall2(NR_FS_MKDIR, path.as_ptr() as u64, path.len() as u64)
}

/// Remove an empty directory: [`ENOTEMPTY`] when it is not, [`ENOTDIR`] when it
/// is a file, [`EBUSY`] while a process has it open.
#[inline]
pub fn fs_rmdir(path: &[u8]) -> i64 {
    arch::syscall2(NR_FS_RMDIR, path.as_ptr() as u64, path.len() as u64)
}

/// Rename a regular file, preserving its storage slot and any source fds.
/// Renaming onto an unopened regular file replaces it; directories and open
/// destinations are refused with `EPERM`. Identical source/destination paths
/// succeed when they name an existing regular file.
#[inline]
pub fn fs_rename(old: &[u8], new: &[u8]) -> i64 {
    arch::syscall4(
        NR_FS_RENAME,
        old.as_ptr() as u64,
        old.len() as u64,
        new.as_ptr() as u64,
        new.len() as u64,
    )
}

/// Decode the little-endian `size` field of a `Stat` record. `None` when
/// the record is short. No allocation, no panic.
#[inline]
pub fn stat_size(record: &[u8]) -> Option<u64> {
    if record.len() < STAT_LEN {
        return None;
    }
    let mut size = 0u64;
    for (i, b) in record[..8].iter().enumerate() {
        size |= (*b as u64) << (8 * i);
    }
    Some(size)
}

/// Decode one `Readdir` record's name into `out`; `None` for a malformed
/// record. The returned slice borrows `out`.
#[inline]
pub fn dirent_name<'a>(record: &[u8], out: &'a mut [u8; DIRENT_NAME]) -> Option<&'a [u8]> {
    if record.len() < DIRENT_LEN {
        return None;
    }
    let n = record[1] as usize;
    if n == 0 || n > DIRENT_NAME {
        return None;
    }
    out[..n].copy_from_slice(&record[2..2 + n]);
    Some(&out[..n])
}

// --- Hito 5: network syscalls ---------------------------------------------

/// Resolve `name` through the kernel-owned DNS socket. On success writes
/// four IPv4 octets into `out[..4]` and returns them packed **big-endian**
/// (`10.0.2.3` → `0x0a00_0203`); a negative value is an errno. Only IPv4
/// literals and hosts on the kernel's TLS/DNS whitelist are accepted —
/// the kernel never hands a resolver object to user space.
#[inline]
pub fn dns_resolve(name: &[u8], out: &mut [u8]) -> i64 {
    arch::syscall4(
        NR_DNS_RESOLVE,
        name.as_ptr() as u64,
        name.len() as u64,
        out.as_mut_ptr() as u64,
        out.len() as u64,
    )
}

/// Open a TCP connection to `ip` (exactly four octets) and `port`. Returns
/// an opaque handle (negative = errno); the kernel owns the socket and
/// polls it, the process only ever holds the handle.
#[inline]
pub fn sock_connect(ip: &[u8], port: u16) -> i64 {
    arch::syscall3(
        NR_SOCK_CONNECT,
        ip.as_ptr() as u64,
        ip.len() as u64,
        port as u64,
    )
}

/// Send up to `bytes.len()` bytes on an opaque socket handle.
#[inline]
pub fn sock_send(handle: i64, bytes: &[u8]) -> i64 {
    arch::syscall3(
        NR_SOCK_SEND,
        handle as u64,
        bytes.as_ptr() as u64,
        bytes.len() as u64,
    )
}

/// Receive bytes into `buf`. Returns the byte count, `0` on peer FIN or
/// [`EAGAIN`] when nothing is ready yet (then `yield_now` and retry), or a
/// negative errno.
#[inline]
pub fn sock_recv(handle: i64, buf: &mut [u8]) -> i64 {
    arch::syscall3(
        NR_SOCK_RECV,
        handle as u64,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
    )
}

/// Close an opaque socket handle. `0` on success, negative errno otherwise.
#[inline]
pub fn sock_close(handle: i64) -> i64 {
    arch::syscall1(NR_SOCK_CLOSE, handle as u64)
}

/// Make a listener (`73`) and return its opaque handle, without binding. Pass it
/// to [`sock_bind`], then [`sock_listen`]. A process can have as many as there is
/// memory for (`-12` `ENOMEM`); `-13` `EPERM` when this boot has no server sockets.
#[inline]
pub fn sock_open() -> i64 {
    arch::syscall0(NR_SOCK_OPEN)
}

/// Bind a listener to an IP and port. `0` on success, negative errno: `-1`
/// `EINVAL` if somebody listens on the port or the listener has one, `-12`
/// `ENOMEM`, `-13` `EPERM` for a bad handle or a port of the SSH service.
#[inline]
pub fn sock_bind(handle: i64, ip: &[u8], port: u16) -> i64 {
    arch::syscall4(
        NR_SOCK_BIND,
        handle as u64,
        ip.as_ptr() as u64,
        ip.len() as u64,
        port as u64,
    )
}

/// Let `backlog` connections wait besides the next one that is accepted. `0` on
/// success, negative errno (`-12` `ENOMEM`: there is no memory for so many).
#[inline]
pub fn sock_listen(handle: i64, backlog: u64) -> i64 {
    arch::syscall2(NR_SOCK_LISTEN, handle as u64, backlog)
}

/// Accept ONE pending connection of a listener, which goes on listening. Returns a new
/// socket handle on success, or negative errno (`-11` `EAGAIN` if no connection pending,
/// `-12` `ENOMEM` if there is no memory to accept it now: it goes on waiting, `-13` `EPERM`
/// if the handle is no listener with a port).
#[inline]
pub fn sock_accept(handle: i64) -> i64 {
    arch::syscall1(NR_SOCK_ACCEPT, handle as u64)
}

/// Send up to `bytes.len()` bytes on a connected socket. Returns bytes sent (may be
/// less than requested), or negative errno (`-11` `EAGAIN` if no progress possible).
#[inline]
pub fn sock_send2(handle: i64, bytes: &[u8]) -> i64 {
    arch::syscall3(
        NR_SOCK_SEND2,
        handle as u64,
        bytes.as_ptr() as u64,
        bytes.len() as u64,
    )
}

/// Receive bytes into `buf`. Returns bytes copied, `0` on orderly close, or negative
/// errno (`-11` `EAGAIN` if no data available).
#[inline]
pub fn sock_recv2(handle: i64, buf: &mut [u8]) -> i64 {
    arch::syscall3(
        NR_SOCK_RECV2,
        handle as u64,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
    )
}

/// Close an accepted connection, or a listener; what that one accepted goes on. `0` on
/// success, `-1` `EINVAL` if handle invalid.
#[inline]
pub fn sock_close2(handle: i64) -> i64 {
    arch::syscall1(NR_SOCK_CLOSE2, handle as u64)
}

/// Copy the boot's staged sshd key block into `out` (`77`). `out` must be
/// exactly 64 bytes (`host_seed ‖ authorized ed25519 public key`). Returns `64`
/// on success; `-13` `EPERM` when the caller is not the spawned ring-3 sshd,
/// the block was already taken, or this boot staged no keys; `-1` `EINVAL` for
/// a wrong length; `-2` `EFAULT` for a bad buffer.
#[inline]
pub fn sshd_keys(out: &mut [u8]) -> i64 {
    arch::syscall2(NR_SSHD_KEYS, out.as_mut_ptr() as u64, out.len() as u64)
}

/// Run one remote command (`80`) and return `(status << 32) | bytes written`,
/// or a negative errno (`-13` `EPERM` for any process but the ring-3 sshd).
/// Blocks until the command ends. Call it only for an authenticated peer: the
/// kernel cannot check that. `conn` is the connection of that peer, from
/// [`sock_accept`], which `screenshot` needs; a handle of no connection is not an
/// error. `-11` `EAGAIN`: nothing ran, try again.
#[inline]
pub fn sshd_exec(cmd: &[u8], out: &mut [u8; SSHD_EXEC_OUT_CAP], conn: i64) -> i64 {
    arch::syscall5(
        NR_SSHD_EXEC,
        cmd.as_ptr() as u64,
        cmd.len() as u64,
        out.as_mut_ptr() as u64,
        out.len() as u64,
        conn as u64,
    )
}

/// Driver state as reported by the kernel.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DriverState {
    /// Device detected but no driver attached.
    Detected = 0,
    /// Driver initialized but device not fully operational.
    DriverLoaded = 1,
    /// Driver initialized and device operational.
    Ok = 2,
    /// The device needs a driver and there is none.
    Missing = 3,
}

/// Packed driver info entry (80 bytes), matching the kernel layout.
#[repr(C, packed)]
#[derive(Clone, Copy, Debug)]
pub struct DriverInfoEntry {
    pub bus: u8,
    pub device: u8,
    pub function: u8,
    _reserved0: u8,
    pub vendor_id: u16,
    pub device_id: u16,
    pub class: u8,
    pub subclass: u8,
    pub prog_if: u8,
    pub revision: u8,
    pub state: u8,
    pub name: [u8; 64],
    _reserved1: [u8; 3],
}

const _: () = assert!(core::mem::size_of::<DriverInfoEntry>() == DRIVER_INFO_ENTRY_SIZE);

/// Query the kernel's driver table. `out` must be a multiple of
/// `DRIVER_INFO_ENTRY_SIZE`. Returns the number of bytes written on success,
/// or a negative errno. `count_out` receives the number of entries.
#[inline]
pub fn driver_info(out: &mut [u8], count_out: &mut u64) -> i64 {
    if !out.len().is_multiple_of(DRIVER_INFO_ENTRY_SIZE) {
        return EINVAL;
    }
    let ret = arch::syscall3(
        NR_DRIVER_INFO,
        out.as_mut_ptr() as u64,
        out.len() as u64,
        count_out as *mut u64 as u64,
    );
    if ret >= 0 {
        *count_out = (ret as usize / DRIVER_INFO_ENTRY_SIZE) as u64;
    }
    ret
}

/// What the system does to get the drivers that are missing: one record of
/// `mmpolicy::drivers` for each device, in the order of [`driver_info`].
/// Returns the bytes written, 0 when nobody looks for any, [`EINVAL`] when not
/// one record fits, or [`EPERM`] to every program but the
/// `/APPS/DRIVERS.ELF` that the desktop started.
#[inline]
pub fn driver_work(out: &mut [u8]) -> i64 {
    arch::syscall2(NR_DRIVER_WORK, out.as_mut_ptr() as u64, out.len() as u64)
}

/// The person's answer about what [`driver_work`] shows for the device at
/// `location` (`mmpolicy::drivers::location_word`), in the record with this
/// `revision`. Yes to a
/// waiting one stores it, and yes to a declined one asks for it again. Returns
/// 0, [`EAGAIN`] when that is not what is being asked (any more), or [`EPERM`]
/// as [`driver_work`].
#[inline]
pub fn driver_answer(location: u64, revision: u64, yes: bool) -> i64 {
    arch::syscall3(NR_DRIVER_ANSWER, location, revision, u64::from(yes))
}

/// What the system did last for the person: the lines of the account console,
/// newest last. Each is the mark (`en curso`, `listo`, `error` or blank) in
/// eight columns, a space, ASCII text and a line feed. Returns the bytes
/// written: the newest lines that fit whole, and
/// `mmpolicy::steps::LOG_BYTES` hold them all. [`EINVAL`] when `out` is shorter
/// than `mmpolicy::steps::LINE_BYTES`, or [`EPERM`] to every program but the
/// desktop.
#[inline]
pub fn steplog_read(out: &mut [u8]) -> i64 {
    arch::syscall2(NR_STEPLOG_READ, out.as_mut_ptr() as u64, out.len() as u64)
}

/// The person wants the drivers tried again now. A wait that the service asked
/// for still counts. Returns 0, [`EAGAIN`] when nobody looks for drivers (any
/// more), or [`EPERM`] to every program but the desktop.
#[inline]
pub fn driver_retry() -> i64 {
    arch::syscall0(NR_DRIVER_RETRY)
}

/// Turn the computer off, with the files on the disk. It only returns if the
/// computer is still on: [`EIO`], or [`EPERM`] to every program but the desktop.
#[inline]
pub fn power_off() -> i64 {
    arch::syscall0(NR_POWER_OFF)
}

/// [`sshd_state`]: does the SSH server run? One of [`SSHD_STOPPED`],
/// [`SSHD_RUNNING`] and [`SSHD_NOT_INSTALLED`].
pub const SSHD_QUERY: u64 = 0;
/// [`sshd_state`]: start it.
pub const SSHD_ENABLE: u64 = 1;
/// [`sshd_state`]: stop it, with the connection it has.
pub const SSHD_DISABLE: u64 = 2;
pub const SSHD_STOPPED: i64 = 0;
pub const SSHD_RUNNING: i64 = 1;
/// This boot did not bring the server, its keys or a network.
pub const SSHD_NOT_INSTALLED: i64 = 2;

/// Ask about the SSH server, start it or stop it. The last two return 0, also
/// when there was nothing to do, [`ENOENT`] when it is not installed, or
/// [`EAGAIN`] while it is still ending or when there is no place for it.
/// [`EPERM`] to every program but the desktop.
#[inline]
pub fn sshd_state(op: u64) -> i64 {
    // The second argument is not used yet.
    arch::syscall2(NR_SSHD_STATE, op, 0)
}

/// Bytes of a record of [`kernel_log_read`] before its text: the number of the
/// line (`u64`, little endian) and the length of the text (`u8`).
pub const KERNEL_LOG_HEADER: usize = 9;
/// Bytes that hold any record, its text of up to 160 included.
pub const KERNEL_LOG_RECORD_MAX: usize = KERNEL_LOG_HEADER + 160;

/// The lines that the kernel wrote on the serial port after number `seq`,
/// oldest first; the first line has number 1. Returns the bytes written, all of
/// them whole records, or 0 when there is no newer line. The kernel keeps
/// 16 KiB: a gap in the numbers means that the lines are gone. It never waits.
/// [`EINVAL`] when `out` is shorter than [`KERNEL_LOG_RECORD_MAX`], or [`EPERM`]
/// to every program but the desktop.
#[inline]
pub fn kernel_log_read(seq: u64, out: &mut [u8]) -> i64 {
    arch::syscall3(
        NR_KERNEL_LOG_READ,
        seq,
        out.as_mut_ptr() as u64,
        out.len() as u64,
    )
}

/// Let the program `pid` use the file or directory `root` and all below it,
/// until it ends or [`fs_revoke`]. `root` has no slash at the end and at most 64
/// bytes. A program begins with none, so it can open nothing. [`EINVAL`] when
/// `pid` does not live or `root` is not such a path, [`ENOMEM`] when the program
/// has 8, or [`EPERM`] to every program but the desktop.
#[inline]
pub fn fs_grant(pid: u32, root: &[u8]) -> i64 {
    change_roots(NR_FS_GRANT, pid, root)
}

/// Take back exactly what [`fs_grant`] gave. The files that `pid` has open stay
/// open. [`EINVAL`] when `root` is none of its roots, or [`EPERM`] to every
/// program but the desktop.
#[inline]
pub fn fs_revoke(pid: u32, root: &[u8]) -> i64 {
    change_roots(NR_FS_REVOKE, pid, root)
}

#[inline]
fn change_roots(nr: u64, pid: u32, root: &[u8]) -> i64 {
    arch::syscall3(nr, pid.into(), root.as_ptr() as u64, root.len() as u64)
}

/// Longest text that the clipboard takes (the kernel's `CLIPBOARD_CAP`).
pub const CLIP_CAP: usize = 4096;

/// Replace the global clipboard selection with `bytes` (`74`). Returns `0` on
/// success, `-1` `EINVAL` when the payload is larger than the 4 KiB cap (the
/// previous selection is unchanged), or `-2` `EFAULT` for a bad buffer. Access
/// is global: any process may call it, and there is no `EPERM`.
#[inline]
pub fn clip_set(bytes: &[u8]) -> i64 {
    arch::syscall2(NR_CLIP_SET, bytes.as_ptr() as u64, bytes.len() as u64)
}

/// Copy the clipboard selection into `buf` (`75`). Returns the byte count (`0`
/// when the selection is empty), `-1` `EINVAL` when `buf` is smaller than the
/// selection — in which case `buf` is left byte-for-byte untouched — or `-2`
/// `EFAULT` for a bad buffer.
#[inline]
pub fn clip_get(buf: &mut [u8]) -> i64 {
    arch::syscall2(NR_CLIP_GET, buf.as_mut_ptr() as u64, buf.len() as u64)
}

/// Empty the clipboard selection (`76`). Always returns `0`.
#[inline]
pub fn clip_clear() -> i64 {
    arch::syscall0(NR_CLIP_CLEAR)
}

/// Upgrade a connected plain handle to TLS for `host`. The kernel checks
/// `host` against the pinned-root whitelist before doing any handshake and
/// returns a **new** opaque handle (negative = errno).
#[inline]
pub fn tls_upgrade(handle: i64, host: &[u8]) -> i64 {
    arch::syscall3(
        NR_TLS_UPGRADE,
        handle as u64,
        host.as_ptr() as u64,
        host.len() as u64,
    )
}

// --- ALLOC_P0: anonymous user pages ---------------------------------------

/// Map `len` bytes of zeroed, anonymous, user-RW memory. The kernel rounds
/// the length up to whole pages and chooses a page-aligned address in the
/// current process's allocation window. `len == 0` is invalid, and more than the
/// memory that is free for programs is `ENOMEM`. The page below the mapping stays
/// unmapped while it lives. [`munmap`] frees its addresses for later mappings.
///
/// This is intentionally not a Linux-compatible `mmap`: there are no hints,
/// protection flags, file descriptors, or shared mappings yet.
#[inline]
pub fn mmap(len: usize) -> Result<core::ptr::NonNull<u8>, i64> {
    let ret = arch::syscall1(NR_MMAP, len as u64);
    if ret < 0 {
        return Err(ret);
    }
    core::ptr::NonNull::new(ret as *mut u8).ok_or(EFAULT)
}

/// Unmap one complete mapping returned by [`mmap`]. `len` must be the exact
/// requested length; partial unmapping, splitting, and arbitrary addresses
/// are rejected. Returns `0` on success or a negative errno; after an error, also
/// `ENOMEM`, the mapping is still there.
#[inline]
pub fn munmap(ptr: core::ptr::NonNull<u8>, len: usize) -> i64 {
    arch::syscall2(NR_MUNMAP, ptr.as_ptr() as u64, len as u64)
}

/// Map zero-filled anonymous user-RW memory at a power-of-two alignment.
/// `flags` must be [`MEM_MAP_DEFAULT`]. The mapping is like those of [`mmap`]:
/// [`munmap`] with the returned pointer and the original `len` releases it.
/// Errors match `mmap`.
#[inline]
pub fn mem_map_aligned(len: usize, align: u64, flags: u64) -> Result<core::ptr::NonNull<u8>, i64> {
    let ret = arch::syscall3(NR_MEM_MAP_ALIGNED, len as u64, align, flags);
    if ret < 0 {
        return Err(ret);
    }
    core::ptr::NonNull::new(ret as *mut u8).ok_or(EFAULT)
}

/// Serialize the calling process's argv/environment record into `out`.
/// Returns the whole record length or a negative errno; short buffers are
/// refused without a partial write. Wire format: `ARGV`, version 1, the low byte
/// of `argc`, `envc`, the high byte of `argc`, little-endian `u16` payload offsets, then the
/// NUL-terminated strings. `envc` is currently zero.
#[inline]
pub fn proc_args(out: &mut [u8]) -> i64 {
    arch::syscall2(NR_PROC_ARGS, out.as_mut_ptr() as u64, out.len() as u64)
}

// --- UAL-4b: shared pixel surfaces ----------------------------------------

/// Create a kernel-owned, zero-filled 32-bpp surface. The handle is opaque and
/// generation-checked; a negative result is [`EINVAL`] (a zero
/// dimension, or more than the 1 GiB of addresses of a process), [`ENOMEM`] (no
/// memory for it, which is the only limit), or [`EPERM`] (PID0).
#[inline]
pub fn gfx_surface_create(width: u64, height: u64) -> i64 {
    arch::syscall2(NR_GFX_SURFACE_CREATE, width, height)
}

/// Map a created surface into a kernel-chosen, page-aligned user VA. Ring 3
/// writes pixels at that address with ordinary stores. After an unmap the address
/// may be given out again, also by `mmap`. A negative result is an
/// errno; a stale handle or an already mapped surface is [`EINVAL`].
#[inline]
pub fn gfx_surface_map(handle: i64) -> i64 {
    arch::syscall1(NR_GFX_SURFACE_MAP, handle as u64)
}

/// Sample up to 64 KiB from a surface's physical frames into `buf`. `offset`
/// is relative to the first pixel, not the page-rounded mapping. Returns the
/// byte count or a negative errno.
#[inline]
pub fn gfx_surface_read(handle: i64, offset: u64, buf: &mut [u8]) -> i64 {
    arch::syscall4(
        NR_GFX_SURFACE_READ,
        handle as u64,
        offset,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
    )
}

/// Release a surface whether or not it was mapped. A mapped surface's handle
/// and VA are both retired; a never-mapped surface's handle and frames are
/// retired without a VA to clear. Later use of a stale handle is [`EINVAL`].
/// Returns `0` on success or a negative errno.
#[inline]
pub fn gfx_surface_unmap(handle: i64) -> i64 {
    arch::syscall1(NR_GFX_SURFACE_UNMAP, handle as u64)
}

/// Query the real framebuffer dimensions from the kernel.
/// Returns `(width << 32) | height` on success, or a negative errno (`ENOENT` if no real framebuffer).
#[inline]
pub fn gfx_framebuffer_size() -> i64 {
    arch::syscall0(NR_GFX_FRAMEBUFFER_SIZE)
}

// --- UAL-5: ring-3 compositor windows --------------------------------------

/// Register a mapped shared surface as a window without presenting it. The
/// client rectangle is exactly the surface's size. Returns a positive opaque,
/// generation-checked window id or a negative errno.
#[inline]
pub fn gfx_window_create(surface: i64, x: i32, y: i32, title: &[u8]) -> i64 {
    arch::syscall5(
        NR_GFX_WINDOW_CREATE,
        surface as u64,
        x as u64,
        y as u64,
        title.as_ptr() as u64,
        title.len() as u64,
    )
}

/// Render and synchronously flush the complete scene for a live owned window.
/// Returns `0` on success or a negative errno; a stale surface leaves the
/// window registered so it can still be destroyed.
#[inline]
pub fn gfx_window_present(window: i64) -> i64 {
    arch::syscall1(NR_GFX_WINDOW_PRESENT, window as u64)
}

/// Remove a live owned window, retire its id generation, and re-present the
/// remaining scene. Returns `0` on success or a negative errno.
#[inline]
pub fn gfx_window_destroy(window: i64) -> i64 {
    arch::syscall1(NR_GFX_WINDOW_DESTROY, window as u64)
}

// --- UAL-6: ring-3 input events --------------------------------------------

/// Decoded form of the kernel's fixed 16-byte event record. `a` and `b` are
/// signed so mouse deltas keep their sign; a key uses only `a`. `c` carries
/// the mouse button bitmask (left 1, right 2, middle 4), or zero for a key.
/// The two reserved wire bytes at offsets 2–3 are checked and not retained.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventRecord {
    pub kind: u8,
    pub flags: u8,
    pub a: i32,
    pub b: i32,
    pub c: u32,
}

const _: () = assert!(core::mem::size_of::<EventRecord>() == EVENT_RECORD_LEN);

impl EventRecord {
    /// Decode one complete little-endian record. Returns `None` for a short
    /// slice, nonzero reserved bytes, an unknown kind, malformed flags, an
    /// invalid key code/payload, or unknown mouse button bits. No input length
    /// or field can cause an out-of-bounds read.
    pub fn from_bytes(bytes: &[u8]) -> Option<EventRecord> {
        if bytes.len() < EVENT_RECORD_LEN || bytes[2] != 0 || bytes[3] != 0 {
            return None;
        }
        let kind = bytes[0];
        let flags = bytes[1];
        let a = i32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        let b = i32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        let c = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
        let valid = match kind {
            1 => flags == 0 && (1..=0x87).contains(&a) && b == 0 && c == 0,
            2 => flags & !0x03 == 0 && c & !0x07 == 0,
            _ => false,
        };
        valid.then_some(EventRecord {
            kind,
            flags,
            a,
            b,
            c,
        })
    }
}

/// Poll one 16-byte keyboard/mouse event record without waiting. Returns 16,
/// `0` when no event is ready, or a negative errno. The first ring-3 input
/// consumer owns the console's input token exclusively.
#[inline]
pub fn gfx_event_read(buf: &mut [u8]) -> i64 {
    gfx_event_read_raw(buf.as_mut_ptr(), buf.len())
}

/// Raw-address form of [`gfx_event_read`]. The pointer is passed as an integer
/// and is never dereferenced here; the kernel validates exactly the 16 bytes it
/// writes. This permits fail-closed proofs without constructing an invalid
/// Rust slice.
#[inline]
pub fn gfx_event_read_raw(buf: *mut u8, len: usize) -> i64 {
    arch::syscall2(NR_GFX_EVENT_READ, buf as u64, len as u64)
}

/// Wait up to `timeout_ms` for one 16-byte event record. Returns 16, `0` on
/// timeout, or a negative errno. Zero means poll once without waiting; values
/// above 60,000 ms are `EINVAL`. The kernel halts between 10 ms PIT polls.
#[inline]
pub fn gfx_wait_event(buf: &mut [u8], timeout_ms: u64) -> i64 {
    gfx_wait_event_raw(buf.as_mut_ptr(), buf.len(), timeout_ms)
}

/// Raw-address form of [`gfx_wait_event`], with the same no-invalid-slice
/// guarantee as [`gfx_event_read_raw`].
#[inline]
pub fn gfx_wait_event_raw(buf: *mut u8, len: usize, timeout_ms: u64) -> i64 {
    arch::syscall3(NR_GFX_WAIT_EVENT, buf as u64, len as u64, timeout_ms)
}

// --- Hito 6: processes and IPC (kernel spawn.rs / ipc.rs) -----------------

/// `WNOHANG` flag for [`waitpid`]: answer `0` instead of [`EBUSY`] while
/// nothing is reapable yet.
pub const WNOHANG: u64 = 1;

/// Hard cap per IPC inbox, in bytes (kernel `ipc::IPC_CAP`; four KiB are
/// statically allocated per live process). `ipc_send`/`ipc_recv` lengths
/// above this are refused with [`EINVAL`].
pub const IPC_CAP: usize = 4 * 1024;

/// Tag that makes an IPC target unmistakably an IPC handle (console fds
/// start at 0, volume fds at `0x4000_0000`; same constant as kernel
/// `ipc::IPC_TAG`).
pub const IPC_TAG: u64 = 0x5000_0000;

/// Number of low PID bits that carry the slot index (the kernel's
/// `process::PID_SLOT_BITS`). The generation lives in the upper 24 bits.
pub const PID_SLOT_BITS: u32 = 8;

/// Opaque IPC handle for `pid` (kernel `ipc::handle`). The user only ever
/// passes this value back; it is not a table index, and no user code can
/// construct an inbox address from it.
///
/// Layout (u64): bits [63:32] = generation, bits [31:8] = IPC_TAG,
/// bits [7:0] = slot. The handle carries **slot + generation** so a stale
/// handle cannot alias a recycled slot after the original process exited
/// (the same invariant as every other per-PID table). The kernel rejects a
/// handle whose generation does not match the live inbox owner.
#[inline]
pub fn ipc_handle(pid: u32) -> u64 {
    let slot = u64::from(pid & ((1 << PID_SLOT_BITS) - 1));
    let generation = u64::from(pid >> PID_SLOT_BITS);
    IPC_TAG | (generation << 32) | slot
}

/// Spawn a child process from the kernel's one registered user executable.
///
/// The kernel only accepts the image staged for this boot (the smoke volume
/// carries `/CHILD.ELF`, kernel `spawn::CHILD_IMAGE`); any other path is a
/// lookup failure, never a silent fallback. `argv` is a flat, NUL-separated
/// and NUL-terminated blob, with as many arguments as fit in a quarter of the
/// child's stack and in the largest record of [`proc_args`] (kernel
/// `mmpolicy::stack::argv_fits`); a larger one is [`E2BIG`]. The kernel writes
/// `argc`, the first two argv pointers and the spawning pid at the top of that
/// stack ([`ARGV_BASE`]), and the strings below them; a process that was loaded
/// but never spawned reads `argc == 0` there.
///
/// The child starts `Ready` but nothing runs until this process calls
/// [`yield_now`] — there is no implicit context switch inside a syscall.
///
/// Returns the child pid, or a negative errno: [`EINVAL`] (empty/over-long
/// path, unknown image, malformed argv blob, no staged executable, malformed
/// ELF), [`EPERM`] (the bounded child table is full — a live child is never
/// overwritten — or the scheduler refused the spawn), [`E2BIG`] (the arguments
/// do not fit), [`EFAULT`] (unmapped pointer, an argv without its last NUL, or
/// the argv block could not be written).
#[inline]
pub fn spawn(path: &[u8], argv: &[u8]) -> i64 {
    arch::syscall4(
        NR_SPAWN,
        path.as_ptr() as u64,
        path.len() as u64,
        argv.as_ptr() as u64,
        argv.len() as u64,
    )
}

/// Spawn a child process from an ELF image resolved by VFS path.
///
/// Same argv contract as [`spawn`], but the executable is read from `path`
/// (syscall 61, `spawn_path`): a program of the store at
/// `/APPS/<NAME>.ELF`, or a file of the volume. Returns the child pid, or a
/// negative errno: [`ENOENT`] (no such program), [`E2BIG`] (the program or
/// its arguments are too large), [`ENOEXEC`] (not a valid ELF), [`EAGAIN`] (the process or child
/// table is full), [`EIO`] (the disk could not be read), [`ENOMEM`], and
/// [`EINVAL`]/[`EFAULT`] for a malformed argument.
#[inline]
pub fn spawn_path(path: &[u8], argv: &[u8]) -> i64 {
    arch::syscall4(
        NR_SPAWN_PATH,
        path.as_ptr() as u64,
        path.len() as u64,
        argv.as_ptr() as u64,
        argv.len() as u64,
    )
}

/// What a child has as one of its descriptors 0, 1 and 2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stdio {
    /// What this process has in the same place: the console, unless it was
    /// started with [`spawn_with_stdio`] itself.
    Inherit,
    /// Reads end at once, and writes go nowhere.
    Null,
    /// An end of [`pipe_create`]: the read end for 0, the write end for 1 and 2,
    /// which may be the same one.
    Pipe(u64),
    /// A file of [`open`], open for reading for 0, and for writing for 1 and 2. The
    /// child shares it: what one of the two reads or writes moves the position of
    /// the other. Each closes its own descriptor.
    File(u64),
}

impl Stdio {
    fn value(self) -> u64 {
        match self {
            Stdio::Inherit => 0,
            Stdio::Null => 1,
            Stdio::Pipe(fd) if fd & PIPE_FD_TAG != 0 => fd,
            // The kernel refuses it, instead of reading a small number as one
            // of the others.
            Stdio::File(fd) if fd >> 28 == FILE_FD_TAG >> 28 => fd,
            Stdio::Pipe(_) | Stdio::File(_) => u64::MAX,
        }
    }
}

fn stdio_map(stdio: [Stdio; 3]) -> [u8; STDIO_MAP_LEN] {
    let mut map = [0; STDIO_MAP_LEN];
    for (value, std) in map.chunks_exact_mut(8).zip(stdio) {
        value.copy_from_slice(&std.value().to_le_bytes());
    }
    map
}

/// [`spawn_path`] with what the child has as its input, output and error
/// (syscall 94, `spawn_stdio`). The child gets no other pipe end or file of this
/// process.
///
/// This process keeps its own ends: close the ones that the child got, or the
/// pipe never ends. The child uses 0, 1 and 2 with [`fs_read`], [`fs_write`] and
/// [`fs_close`], and also with [`read`] and [`write`], which then behave like a
/// pipe: a short count, and [`EAGAIN`] while it is full or empty.
///
/// Returns the child pid, an errno of [`spawn_path`], or for the map: [`EINVAL`]
/// (not an open pipe end or file of this process), [`EPERM`] (the wrong end of the
/// pipe, or a file that is not open for that) or [`ENOMEM`] (no memory for one more
/// owner).
#[inline]
pub fn spawn_with_stdio(path: &[u8], argv: &[u8], stdio: [Stdio; 3]) -> i64 {
    let map = stdio_map(stdio);
    arch::syscall6(
        NR_SPAWN_STDIO,
        path.as_ptr() as u64,
        path.len() as u64,
        argv.as_ptr() as u64,
        argv.len() as u64,
        map.as_ptr() as u64,
        map.len() as u64,
    )
}

/// Most programs [`app_list`] names.
pub const APP_LIST_MAX: usize = 64;
/// Longest program name.
pub const APP_NAME_CAP: usize = 8;
/// A buffer this long is always enough for [`app_list`].
pub const APP_LIST_CAP: usize = APP_LIST_MAX * (APP_NAME_CAP + 1);

/// Write the names of the programs in the store into `out`, sorted, each as
/// `<NAME>\n` without its `.ELF`. Returns the bytes written, `0` when there
/// are none, or a negative errno ([`EINVAL`] when `out` is too small).
#[inline]
pub fn app_list(out: &mut [u8]) -> i64 {
    arch::syscall2(NR_APP_LIST, out.as_mut_ptr() as u64, out.len() as u64)
}

/// Poll one child's waitable status — a bounded poll, never a block.
///
/// `pid == 0` reaps any terminated child of this process (lowest live pid
/// wins); a specific `pid` must name a child of this process. The table is
/// indexed by slot, so a stale pid can never alias another parent's child.
/// Returns the child's exit code on the one successful reap (each exited
/// child can be reaped exactly once), [`EBUSY`] while the child is still
/// alive (call [`yield_now`] and retry), `0` when [`WNOHANG`] is set and
/// nothing is reapable, and [`EINVAL`] for an unknown or already-reaped
/// pid.
///
/// Note the kernel's actual contract: `WNOHANG`'s "nothing to reap" answer
/// is also `0`, indistinguishable from a genuine exit code `0` — a caller
/// that must tell the two apart cannot use [`WNOHANG`].
#[inline]
pub fn waitpid(pid: u32, opts: u64) -> i64 {
    arch::syscall2(NR_WAITPID, u64::from(pid), opts)
}

/// Reap the lowest-pid exited child of this process. On success, writes its
/// pid as little-endian `u32` into `out_pid[..4]` and returns its exit code.
/// With no reapable child, returns `0` for [`WNOHANG`] or [`EBUSY`] otherwise.
/// `out_pid` must contain at least four bytes; only those four are written.
#[inline]
pub fn wait_any(out_pid: &mut [u8], opts: u64) -> i64 {
    arch::syscall3(
        NR_WAIT_ANY,
        out_pid.as_mut_ptr() as u64,
        out_pid.len() as u64,
        opts,
    )
}

/// Create an anonymous pipe. `out` must be exactly [`PIPE_FDS_LEN`] bytes;
/// the kernel writes the read fd then the write fd as little-endian `u64`s.
/// Returns `0`, `EINVAL` for the wrong length, `EFAULT` for a bad buffer, or
/// `ENOMEM` when there is no memory for one more.
#[inline]
pub fn pipe_create(out: &mut [u8]) -> i64 {
    arch::syscall2(NR_PIPE_CREATE, out.as_mut_ptr() as u64, out.len() as u64)
}

/// Terminate a live child (`pid`), or the caller itself (`pid == 0`, or any
/// `pid` equal to the caller's own). `Kill(0)` deliberately does **not**
/// take the boot-proof exit path: a short-lived child hands control back to
/// its parent with one [`yield_now`] instead of ending the smoke. Returns
/// `0` on success, [`EPERM`] otherwise — PID0 (the ring-0 idle context) is
/// never killable, and a process that is not a live child of the caller is
/// refused. Every termination releases the victim's owned resources before
/// publishing its waitable status.
#[inline]
pub fn kill(pid: u32) -> i64 {
    arch::syscall1(NR_KILL, u64::from(pid))
}

/// Send up to [`IPC_CAP`] bytes into the target's inbox. Returns the byte
/// count on success; a full inbox is refused with [`EPERM`], never
/// truncated, and a forged/invalid handle (anything below [`IPC_TAG`]) is
/// also [`EPERM`]. A length above [`IPC_CAP`] is [`EINVAL`]; an unmapped
/// buffer is [`EFAULT`]. The first message opens the target's inbox, so a
/// child can report before its parent has ever called [`ipc_recv`].
#[inline]
pub fn ipc_send(target: u64, bytes: &[u8]) -> i64 {
    arch::syscall3(
        NR_IPC_SEND,
        target,
        bytes.as_ptr() as u64,
        bytes.len() as u64,
    )
}

/// Drain up to `buf.len()` bytes from the caller's own inbox into `buf`.
/// Returns the byte count, `0` when the inbox is empty (poll — the kernel
/// never blocks a receiver; unread bytes stay queued), or a negative
/// errno: [`EINVAL`] when `buf.len()` exceeds [`IPC_CAP`], [`EFAULT`] for
/// an unmapped buffer, and [`EPERM`] for PID0, which never owns an inbox.
#[inline]
pub fn ipc_recv(buf: &mut [u8]) -> i64 {
    arch::syscall2(NR_IPC_RECV, buf.as_mut_ptr() as u64, buf.len() as u64)
}

/// Close and drain the caller's own inbox (`0` on success). The kernel owns
/// the channel's open flag: a later [`ipc_send`] to this process's handle
/// opens it again as a fresh, empty inbox, and termination drains it in any
/// case ([`EPERM`] for PID0, which never owns one).
#[inline]
pub fn ipc_close() -> i64 {
    arch::syscall0(NR_IPC_CLOSE)
}

/// Create a thread in the calling process. `stack_top` is the aligned
/// one-past-end of a caller-owned user stack and `tls` its nonzero aligned FS
/// base. The new thread starts with `arg` in `rdi`, shares the process CR3,
/// and first runs at a yield, park, or PIT preemption point. [`ThreadStack`] is
/// memory for both, with a guard below the stack.
#[inline]
pub fn thread_create(entry: u64, arg: u64, stack_top: u64, tls: u64) -> i64 {
    arch::syscall4(NR_THREAD_CREATE, entry, arg, stack_top, tls)
}

/// Where things are in the mapping of a [`ThreadStack`]: the stack from its start,
/// and the TLS block above it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ThreadLayout {
    /// Bytes of stack, in whole pages. The TLS block starts there.
    stack: usize,
    /// Bytes of the mapping.
    len: usize,
}

impl ThreadLayout {
    /// At least `stack` bytes of stack. `None` for none at all, or for more than
    /// can be counted.
    fn of(stack: usize) -> Option<Self> {
        if stack == 0 {
            return None;
        }
        let stack = stack.checked_next_multiple_of(ThreadStack::PAGE)?;
        let len = stack.checked_add(ThreadStack::TLS_BYTES)?;
        Some(Self { stack, len })
    }
}

/// The memory of one thread: a stack, and a zeroed page for its TLS above it.
///
/// The stack is at the start of a mapping, and the kernel keeps the page below
/// every mapping unmapped while the mapping lives ([`mmap`]). So a stack that
/// overflows is a page fault, which ends the process, and not a write into the
/// TLS or the memory of another thread. `std` does the same for its threads.
///
/// Dropping it does not release it, because a thread may still be on it: that is
/// [`release`](Self::release), after [`thread_join`].
#[derive(Debug)]
pub struct ThreadStack {
    base: core::ptr::NonNull<u8>,
    layout: ThreadLayout,
}

impl ThreadStack {
    const PAGE: usize = 4096;
    /// Bytes of the TLS block.
    pub const TLS_BYTES: usize = Self::PAGE;

    /// Map at least `stack` bytes of stack, in whole pages. [`EINVAL`] for zero or
    /// more than an address can say, and the errnos of [`mmap`].
    pub fn new(stack: usize) -> Result<Self, i64> {
        let layout = ThreadLayout::of(stack).ok_or(EINVAL)?;
        let base = mmap(layout.len)?;
        Ok(Self { base, layout })
    }

    /// The lowest byte of the stack. The page below it is not mapped.
    pub fn base(&self) -> u64 {
        self.base.as_ptr() as u64
    }

    /// Where the stack starts to grow down from, and the TLS block starts.
    pub fn top(&self) -> u64 {
        self.base() + self.layout.stack as u64
    }

    /// The TLS block, which is the FS base of a thread that [`start`](Self::start)
    /// makes.
    pub fn tls(&self) -> *mut u8 {
        self.base.as_ptr().wrapping_add(self.layout.stack)
    }

    /// [`thread_create`] on this stack: a tid, or a negative errno. At most one
    /// thread may be on it at one time.
    pub fn start(&self, entry: extern "C" fn(u64) -> !, arg: u64) -> i64 {
        let entry = entry as *const () as u64;
        thread_create(entry, arg, self.top(), self.tls() as u64)
    }

    /// Give the memory back, when no thread is on it any more. `0` or the errno of
    /// [`munmap`].
    pub fn release(self) -> i64 {
        munmap(self.base, self.layout.len)
    }
}

/// Wait for one process-local tid and write its exit code exactly once.
/// Unknown, foreign, self, and already-reaped tids return `EINVAL`; a bad
/// output pointer returns `EFAULT` without consuming the exit status.
#[inline]
pub fn thread_join(tid: u32, code_out: &mut i64) -> i64 {
    arch::syscall2(NR_THREAD_JOIN, u64::from(tid), code_out as *mut i64 as u64)
}

/// Nobody will join `tid`: its place is free as soon as it ends, or at once if
/// it already has. `EINVAL` for a tid that is unknown, already joined, or that
/// another thread is joining. Again on a detached thread it is `0` while the
/// thread runs and `EINVAL` once it is gone, which is when its user stack, never
/// freed by the kernel, may be released.
#[inline]
pub fn thread_detach(tid: u32) -> i64 {
    arch::syscall1(NR_THREAD_DETACH, u64::from(tid))
}

/// End the calling thread. The last live thread takes the process-exit path.
/// A correct kernel never returns from this call.
#[inline]
pub fn thread_exit(code: i64) -> ! {
    let _ = arch::syscall1(NR_THREAD_EXIT, code as u64);
    loop {
        core::hint::spin_loop();
    }
}

/// Set the calling thread's FS base. The value must be nonzero, 16-byte
/// aligned, and inside the user address range; rejection changes no state.
#[inline]
pub fn tls_set(base: u64) -> i64 {
    arch::syscall1(NR_TLS_SET, base)
}

/// Park on a shared user word while it equals `expected`. A changed value or
/// explicit wake returns `0`; `timeout_ns == 0` means no deadline, and a real
/// timeout returns `EAGAIN`. An indefinite wait with no runnable sibling is
/// refused with `EINVAL` instead of permanently parking the machine.
#[inline]
pub fn futex_wait(uaddr: *mut u32, expected: u32, timeout_ns: u64) -> i64 {
    arch::syscall3(NR_FUTEX_WAIT, uaddr as u64, u64::from(expected), timeout_ns)
}

/// Wake at most `count` threads waiting on `uaddr` in this process and return
/// the number actually woken. `count == 0` is `EINVAL`; `u32::MAX` wakes all.
#[inline]
pub fn futex_wake(uaddr: *const u32, count: u32) -> i64 {
    arch::syscall2(NR_FUTEX_WAKE, uaddr as u64, u64::from(count))
}

/// The one piece of unsafe in this crate: the raw `int 0x80` wrappers.
mod arch {
    #![allow(unsafe_code)]

    /// Invoke a syscall with no arguments.
    #[inline(always)]
    pub fn syscall0(nr: u64) -> i64 {
        // SAFETY: `int 0x80` is the ABI's entry gate; no memory is passed.
        unsafe { raw(nr, 0, 0, 0, 0, 0, 0) }
    }

    /// Invoke a syscall with one argument.
    #[inline(always)]
    pub fn syscall1(nr: u64, a1: u64) -> i64 {
        // SAFETY: a1 is an integer/small scalar; it is the caller's job to
        // pass valid values for the chosen syscall number.
        unsafe { raw(nr, a1, 0, 0, 0, 0, 0) }
    }

    /// Invoke a syscall with two integer arguments.
    #[inline(always)]
    pub fn syscall2(nr: u64, a1: u64, a2: u64) -> i64 {
        // SAFETY: both arguments are integers, not Rust references. Each
        // kernel handler validates their meaning (VGA coordinates, or a
        // previously registered mapping address and length) before use.
        unsafe { raw(nr, a1, a2, 0, 0, 0, 0) }
    }

    /// Invoke a syscall with three arguments (write's ABI).
    #[inline(always)]
    pub fn syscall3(nr: u64, a1: u64, a2: u64, a3: u64) -> i64 {
        // SAFETY: a2/a3 are a user buffer pointer and length; the kernel
        // validates them with copy_from_user before any dereference. The
        // slice borrow in `write` keeps the buffer alive for the call.
        unsafe { raw(nr, a1, a2, a3, 0, 0, 0) }
    }

    /// Invoke a syscall with four arguments (VGA cells, DNS, spawn, surface read).
    #[inline(always)]
    pub fn syscall4(nr: u64, a1: u64, a2: u64, a3: u64, a4: u64) -> i64 {
        // SAFETY: arguments are integers or raw user-buffer addresses; the
        // selected kernel handler validates their meaning and every pointer.
        // The fourth argument is r10, never rcx (which int 0x80 clobbers).
        unsafe { raw(nr, a1, a2, a3, a4, 0, 0) }
    }

    /// Invoke a syscall with five arguments (window create's ABI).
    #[inline(always)]
    pub fn syscall5(nr: u64, a1: u64, a2: u64, a3: u64, a4: u64, a5: u64) -> i64 {
        // SAFETY: arguments are integers or raw user-buffer addresses; the
        // selected kernel handler validates their meaning and every pointer.
        // The fourth/fifth arguments are r10/r8, never rcx (which int 0x80
        // clobbers).
        unsafe { raw(nr, a1, a2, a3, a4, a5, 0) }
    }

    /// Invoke a syscall with six arguments (spawn with a map of descriptors).
    #[inline(always)]
    pub fn syscall6(nr: u64, a1: u64, a2: u64, a3: u64, a4: u64, a5: u64, a6: u64) -> i64 {
        // SAFETY: as in `syscall5`; the sixth argument is r9.
        unsafe { raw(nr, a1, a2, a3, a4, a5, a6) }
    }

    /// Raw gate. `rax` = number in / i64 result out; args in SysV registers.
    ///
    /// # Safety
    /// The caller must use a valid syscall number and arguments; the kernel
    /// validates every user pointer and never trusts the buffer contents.
    #[inline(always)]
    unsafe fn raw(nr: u64, a1: u64, a2: u64, a3: u64, a4: u64, a5: u64, a6: u64) -> i64 {
        let ret: i64;
        // SAFETY: `int 0x80` transfers control to the kernel's DPL3 gate;
        // `rax`/`rdi`/`rsi`/`rdx`/`r10`/`r8`/`r9` are the documented ABI
        // registers. No `nomem`: the kernel may read the pointed-to user
        // buffer. `nostack`: the instruction itself does not touch our stack
        // (the CPU switches to the kernel stack for the CPL3→0 transition).
        unsafe {
            core::arch::asm!(
                "int 0x80",
                inlateout("rax") nr as i64 => ret,
                in("rdi") a1,
                in("rsi") a2,
                in("rdx") a3,
                in("r10") a4,
                in("r8") a5,
                in("r9") a6,
                options(nostack),
            );
        }
        ret
    }
}

#[cfg(test)]
mod tests {
    use super::{EVENT_RECORD_LEN, EventRecord, IPC_TAG, PID_SLOT_BITS, ipc_handle};
    use super::{FILE_FD_TAG, PIPE_FD_TAG, Stdio, stdio_map};
    use super::{ThreadLayout, ThreadStack};

    /// The TLS block above the stack, so that the stack is at the start of the
    /// mapping, where the kernel's guard is.
    #[test]
    fn a_thread_stack_is_at_the_start_of_its_mapping() {
        let stack = ThreadStack {
            base: core::ptr::NonNull::dangling(),
            layout: ThreadLayout::of(64 * 1024).expect("a layout"),
        };
        assert_eq!(stack.top() - stack.base(), 64 * 1024);
        assert_eq!(stack.tls() as u64, stack.top());
        assert_eq!(stack.layout.len, 64 * 1024 + ThreadStack::TLS_BYTES);
    }

    #[test]
    fn a_thread_stack_has_whole_pages() {
        let sizes = |stack| ThreadLayout::of(stack).map(|it| (it.stack, it.len));
        assert_eq!(sizes(1), Some((4096, 8192)));
        assert_eq!(sizes(4096), Some((4096, 8192)));
        assert_eq!(sizes(4097), Some((8192, 12288)));
        for refused in [0, usize::MAX, usize::MAX - 4095] {
            assert_eq!(sizes(refused), None, "{refused}");
        }
    }

    #[test]
    fn the_stdio_map_has_the_three_values_in_order() {
        let fd = PIPE_FD_TAG | 5;
        let map = stdio_map([Stdio::Pipe(fd), Stdio::Inherit, Stdio::Null]);
        assert_eq!(map[..8], fd.to_le_bytes());
        assert_eq!(map[8..16], 0u64.to_le_bytes());
        assert_eq!(map[16..], 1u64.to_le_bytes());
        // A small number is refused by the kernel, and not another request.
        for fd in [0, 1, 2] {
            assert_eq!(Stdio::Pipe(fd).value(), u64::MAX);
            assert_eq!(Stdio::File(fd).value(), u64::MAX);
        }
        let file = FILE_FD_TAG | 7;
        assert_eq!(Stdio::File(file).value(), file);
        // Neither stands in for the other, nor an IPC handle for a file.
        assert_eq!(Stdio::Pipe(file).value(), u64::MAX);
        assert_eq!(Stdio::File(fd).value(), u64::MAX);
        assert_eq!(Stdio::File(0x5000_0000).value(), u64::MAX);
    }

    fn record(kind: u8, flags: u8, a: i32, b: i32, c: u32) -> [u8; EVENT_RECORD_LEN] {
        let mut bytes = [0u8; EVENT_RECORD_LEN];
        bytes[0] = kind;
        bytes[1] = flags;
        bytes[4..8].copy_from_slice(&a.to_le_bytes());
        bytes[8..12].copy_from_slice(&b.to_le_bytes());
        bytes[12..16].copy_from_slice(&c.to_le_bytes());
        bytes
    }

    #[test]
    fn event_record_decodes_key_and_signed_mouse_fields() {
        let key = EventRecord::from_bytes(&record(1, 0, 0x80, 0, 0));
        assert_eq!(
            key,
            Some(EventRecord {
                kind: 1,
                flags: 0,
                a: 0x80,
                b: 0,
                c: 0,
            })
        );
        let mouse = EventRecord::from_bytes(&record(2, 3, -7, 11, 5));
        assert_eq!(
            mouse,
            Some(EventRecord {
                kind: 2,
                flags: 3,
                a: -7,
                b: 11,
                c: 5,
            })
        );
    }

    #[test]
    fn event_record_refuses_truncation_and_malformed_fields() {
        assert_eq!(EventRecord::from_bytes(&[0; EVENT_RECORD_LEN - 1]), None);
        assert_eq!(EventRecord::from_bytes(&record(0, 0, 0, 0, 0)), None);
        assert_eq!(EventRecord::from_bytes(&record(1, 1, 0x61, 0, 0)), None);
        assert_eq!(EventRecord::from_bytes(&record(1, 0, 0, 0, 0)), None);
        assert_eq!(EventRecord::from_bytes(&record(1, 0, 0x88, 0, 0)), None);
        assert_eq!(EventRecord::from_bytes(&record(1, 0, 0x61, 1, 0)), None);
        assert_eq!(EventRecord::from_bytes(&record(2, 4, 0, 0, 0)), None);
        assert_eq!(EventRecord::from_bytes(&record(2, 0, 0, 0, 8)), None);
        let mut reserved = record(1, 0, 0x61, 0, 0);
        reserved[2] = 1;
        assert_eq!(EventRecord::from_bytes(&reserved), None);
    }

    /// Issue #12 (reemplazo) F3: the IPC handle must carry the slot **and**
    /// the PID generation, so a stale handle can never alias a recycled
    /// slot. This pins the documented layout — bits [63:32] generation,
    /// bits [31:8] `IPC_TAG`, bits [7:0] slot — against the kernel mirror.
    #[test]
    fn ipc_handle_carries_slot_and_generation() {
        // A generation-0 pid keeps the classic `IPC_TAG | slot` form.
        assert_eq!(ipc_handle(0x42), IPC_TAG | 0x42);
        // The documented layout, read back bit-band by bit-band.
        let pid: u32 = 0x01_02_43; // slot 0x43, generation 0x0102
        let handle = ipc_handle(pid);
        assert_eq!(handle & 0xff, u64::from(pid & ((1 << PID_SLOT_BITS) - 1)));
        assert_eq!(handle & 0xffff_ff00, IPC_TAG, "bits [31:8] are the tag");
        assert_eq!(
            (handle >> 32) & 0xffff_ffff,
            u64::from(pid >> PID_SLOT_BITS),
            "bits [63:32] are the generation"
        );
        // The aliasing case the generation kills: the same slot recycled
        // with a different generation must produce a different handle.
        let recycled = ipc_handle(0x02_01_43);
        assert_ne!(recycled, handle);
        assert_ne!(recycled >> 32, handle >> 32);
        assert_eq!(recycled & 0xff, handle & 0xff);
    }
}
