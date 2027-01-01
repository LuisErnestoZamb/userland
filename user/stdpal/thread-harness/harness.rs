//! Host proof for the exact generated thread and futex backends (D6 +
//! UAL-8: syscalls 52–57) — packet 41 §8.5's `thread-harness`.
//!
//! The fake kernel below models the live thread contract
//! (`kernel/src/userland/thread.rs` and `docs/syscall-abi.md` rows 52–57):
//!
//! - **`thread_create` (52)** validates `tls` (non-zero, 16-byte aligned)
//!   and a 16-byte-aligned non-zero `stack_top`, refuses with `EAGAIN` when
//!   there are no frames for one more thread (a test says how many there are,
//!   and no number of threads is too many), assigns a monotonic non-zero tid
//!   (main is 0), and runs the entry on a **real host thread** with `arg`
//!   in the first parameter — so `Thread::new`, the boxed `ThreadInit`,
//!   and the entry trampoline are exercised end-to-end, including `a4`
//!   (the fake records it, which is what proves the four-register seam's
//!   `r10` forwarding).
//! - **`thread_join` (53)** refuses self/unknown/already-reaped tids with
//!   `-1`, refuses a null output pointer with `-2`, and **blocks until the
//!   target is exited** before writing the 8-byte code and reaping exactly
//!   once. The fake joins on its own state, never on the host handle: the
//!   exited host thread parks forever (the kernel's `thread_exit` never
//!   returns, so the backend's post-syscall abort must stay unreachable).
//! - **`thread_exit` (54)** records the code, wakes joiners, and parks the
//!   host thread forever.
//! - **`thread_detach` (93)** refuses an unknown or joined tid, and one that
//!   somebody is joining, with `-1`. A detached thread's frames are free as soon
//!   as it ends, or at once if it has; until then a second call is `0`, and
//!   afterwards `-1`.
//! - **`mmap` (31) and `munmap` (32)** give out the lowest free place in one
//!   block of host memory, with an unmapped page below each mapping, up to the
//!   kernel's number of mappings, and take back whole mappings only.
//! - **`tls_set` (55)** refuses 0 and misaligned bases with `-1` and
//!   records the base on the calling thread.
//! - **`futex_wait` (56)** returns 0 immediately on a value mismatch (the
//!   fast path — the value is read under the same lock `futex_wake` takes,
//!   so a wake cannot slip between the check and the park), parks on a
//!   condvar until woken (`0`), returns `-11` once `timeout_ns` has passed
//!   since the call (a duration, not a clock reading; `0` means none), enforces
//!   the **no-progress rule** (an infinite wait while fewer than two fake
//!   threads are runnable is `-1`; a finite wait is legal even alone), and
//!   returns `-2` for a null address.
//! - **`futex_wake` (57)** refuses `count == 0` (`-1`) and a null address
//!   (`-2`), wakes at most `count` waiters by address identity, and never
//!   touches the word.
//!
//! Mount invariants are packet 41 §8.3's: the seam lives at
//! `sys::reemplazo`, the thread backend at depth 2 and the futex backend at
//! depth 3 so `super::super[::super]::reemplazo` resolves to the one seam,
//! the seam is never `include!`d, and `reemplazo_harness_syscall` is defined
//! exactly once at the crate root. `process::abort` is a **catchable
//! panic** here (not `std::process::abort`) so a fail-loud errno path can
//! be asserted in-process with `catch_unwind`; a panic escaping the
//! backend's `extern "C"` trampoline still aborts the suite, which is the
//! bounded witness for a trampoline that should never reach it.

#![feature(generic_atomic)]
#![forbid(unsafe_op_in_unsafe_fn)]

use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub use std::io;

/// The process's mappings, which are only the threads' stacks and what a test
/// adds, placed as `mmpolicy::VmaSet` does. No test leaves one behind. Taking the
/// stack of a running thread is a failure.
mod memory {
    use super::{BTreeMap, LazyLock, Mutex, State, kernel};
    use std::alloc::{Layout, alloc_zeroed};
    use std::ops::Range;

    pub const PAGE: usize = 4096;
    /// More than any test has mapped at one time, and less than they all map.
    const WINDOW: usize = 8 << 20;
    /// `mmpolicy::MAPPING_GUARD_BYTES`.
    const GUARD: usize = PAGE;

    pub struct Memory {
        start: usize,
        end: usize,
        live: BTreeMap<usize, usize>,
        /// The end of the highest mapping there ever was.
        highest: usize,
    }

    pub static MEMORY: LazyLock<Mutex<Memory>> = LazyLock::new(|| {
        let layout = Layout::from_size_align(WINDOW, PAGE).unwrap();
        // SAFETY: the size is not zero.
        let start = unsafe { alloc_zeroed(layout) } as usize;
        assert_ne!(start, 0);
        Mutex::new(Memory { start, end: start + WINDOW, live: BTreeMap::new(), highest: start })
    });

    impl Memory {
        /// The lowest place with a free page below it and below the next one.
        pub fn map(&mut self, len: u64) -> i64 {
            if len == 0 || len > 1 << 30 {
                return -1; // EINVAL
            }
            let len = (len as usize).next_multiple_of(PAGE);
            let mut base = self.start + GUARD;
            for (&other, &other_len) in &self.live {
                if base + len + GUARD <= other {
                    break;
                }
                base = other + other_len + GUARD;
            }
            if base + len > self.end {
                return -12; // ENOMEM
            }
            // SAFETY: a free part of the block, which nobody uses. The kernel gives
            // zeroed pages, also where there was something before.
            unsafe { (base as *mut u8).write_bytes(0, len) };
            self.live.insert(base, len);
            self.highest = self.highest.max(base + len);
            base as i64
        }

        pub fn unmap(&mut self, base: u64, len: u64) -> i64 {
            let (base, len) = (base as usize, (len as usize).next_multiple_of(PAGE));
            if self.live.get(&base) != Some(&len) {
                return -1; // EINVAL: not one whole mapping
            }
            self.live.remove(&base);
            0
        }
    }

    pub fn munmap(base: u64, len: u64, stacks_in_use: &[u64]) -> i64 {
        let range = base..base + len;
        let in_use = stacks_in_use.iter().any(|tls| range.contains(tls));
        assert!(!in_use, "the stack of a running thread was released");
        MEMORY.lock().unwrap().unmap(base, len)
    }

    /// The mapping that `address` is in.
    pub fn mapping(address: u64) -> Option<Range<usize>> {
        let address = address as usize;
        let memory = MEMORY.lock().unwrap();
        let (&base, &len) = memory.live.range(..=address).next_back()?;
        (address < base + len).then_some(base..base + len)
    }

    pub fn mappings() -> usize {
        MEMORY.lock().unwrap().live.len()
    }

    pub fn highest() -> usize {
        MEMORY.lock().unwrap().highest
    }

    /// The FS bases of the threads that run now, in mapped memory.
    pub fn stacks_in_use() -> Vec<u64> {
        let fake = kernel();
        let running = fake.threads.values().filter(|t| t.state == State::Running);
        running.map(|t| t.tls).filter(|&tls| mapping(tls).is_some()).collect()
    }
}

// The key backend calls `rtabort!` on an invariant violation; this is the
// host equivalent (std's own rtabort prints and aborts the same way).
macro_rules! rtabort {
    ($($arg:tt)*) => {{
        eprintln!("fatal runtime error: {}, aborting", format_args!($($arg)*));
        std::process::abort();
    }};
}

/// The harness's `rt::thread_cleanup`: the real one drops the current
/// thread handle; here it only counts, so the trampoline's call is
/// observable per spawned thread.
mod rt {
    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNT: AtomicUsize = AtomicUsize::new(0);

    pub fn thread_cleanup() {
        COUNT.fetch_add(1, Ordering::SeqCst);
    }

    pub fn count() -> usize {
        COUNT.load(Ordering::SeqCst)
    }
}

/// The harness's `process::abort`: a catchable panic, so tests can assert
/// the fail-loud paths (see the module docs).
mod process {
    pub fn abort() -> ! {
        panic!("reemplazo backend abort");
    }
}

/// Mirror of std's `thread::ThreadInit` (the pinned tree's
/// `thread/lifecycle.rs`): the trampoline reconstructs the box and calls
/// `init()`, which hands back the Rust entry point.
mod thread {
    pub struct ThreadInit {
        pub rust_start: Box<dyn FnOnce() + Send>,
    }

    impl ThreadInit {
        pub(crate) fn init(self: Box<Self>) -> Box<dyn FnOnce() + Send> {
            self.rust_start
        }
    }
}

// File modules keep every `#[path]` base a physically existing directory.
mod sys;
use sys::reemplazo::{reemplazo_syscall3, reemplazo_syscall4};
use sys::sync::futex::reemplazo as futex_pal;
use sys::thread::reemplazo as thread_pal;
use sys::thread_local::key::{LazyKey, get, set};

/// Mirror of std's `thread/current.rs` `set_current` — the exact check that
/// aborts a spawn when the TLS keys are process-local. Each thread has its own
/// table, so a spawned thread's `CURRENT`/`ID` start null even after main
/// published its own identity.
mod current {
    use super::{LazyKey, get, set};

    static CURRENT: LazyKey = LazyKey::new(None);
    static ID: LazyKey = LazyKey::new(None);

    /// The calling thread's stored handle (0 = none).
    pub fn value() -> usize {
        // SAFETY: `CURRENT` belongs to this module.
        unsafe { get(CURRENT.force()) as usize }
    }

    /// std's `set_current`: refuse a second identity on **this** thread.
    pub fn set_current(handle: usize) -> Result<(), usize> {
        if value() != 0 {
            return Err(handle);
        }
        // SAFETY: `ID` belongs to this module.
        let id = unsafe { get(ID.force()) as usize };
        match id {
            0 => {
                // SAFETY: as above.
                unsafe { set(ID.force(), handle as *mut u8) };
            }
            existing if existing == handle => {}
            _ => return Err(handle),
        }
        // SAFETY: as above.
        unsafe { set(CURRENT.force(), handle as *mut u8) };
        Ok(())
    }
}

// Generated by run.py from the live kernel sources before every compilation:
// the thread/futex/yield/clock numbers and the per-process mapping cap.
include!("../target/thread-harness/caps.rs");

thread_local! {
    static CURRENT_TID: Cell<u32> = const { Cell::new(0) };
}

/// What a thread takes from the kernel (row 52).
const THREAD_FRAMES: usize = 5;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Running,
    Exited,
}

struct FakeThread {
    state: State,
    exit_code: i64,
    reaped: bool,
    detached: bool,
    tls: u64,
    stack_top: u64,
}

#[derive(Clone, Copy, Debug)]
struct Call {
    nr: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    a4: u64,
}

struct FakeKernel {
    threads: BTreeMap<u32, FakeThread>,
    next_tid: u32,
    /// `(address, wake flag)` pairs parked in `futex_wait`.
    waiters: Vec<(u64, Arc<AtomicBool>)>,
    /// The tids that a `thread_join` waits for.
    joining: Vec<u32>,
    /// How long a thread takes from its last instruction to its end.
    exit_takes: Duration,
    calls: Vec<Call>,
    /// The start of the timeline that `clock_monotonic` (42) reports and the
    /// futex deadlines are computed on. A test moves it back to give the fake
    /// an uptime.
    start: Instant,
    /// The frames that programs can have for their threads' kernel stacks.
    frames: usize,
    /// When set, the next `thread_create` fails with this errno (the
    /// failure-path test's switch).
    fail_create: Option<i64>,
}

impl FakeKernel {
    fn new() -> Self {
        let mut threads = BTreeMap::new();
        // Main (tid 0) is a live context from the start, and `tls_set` records
        // on it. Its frames are not in the count.
        threads.insert(
            0u32,
            FakeThread {
                state: State::Running,
                exit_code: 0,
                reaped: false,
                detached: false,
                tls: 0,
                stack_top: 0,
            },
        );
        FakeKernel {
            threads,
            next_tid: 1,
            waiters: Vec::new(),
            joining: Vec::new(),
            exit_takes: Duration::ZERO,
            calls: Vec::new(),
            start: Instant::now(),
            frames: usize::MAX,
            fail_create: None,
        }
    }

    fn now_ns(&self) -> u64 {
        self.start.elapsed().as_nanos() as u64
    }

    fn live_count(&self) -> usize {
        self.threads.values().filter(|t| !t.reaped).count()
    }

    /// The no-progress rule's witness: at least two fake contexts are
    /// runnable (the caller plus one sibling that could wake it).
    fn has_runnable_sibling(&self) -> bool {
        self.threads.values().filter(|t| t.state == State::Running && !t.reaped).count() >= 2
    }
}

static KERNEL: LazyLock<Mutex<FakeKernel>> = LazyLock::new(|| Mutex::new(FakeKernel::new()));
static CV: Condvar = Condvar::new();

fn kernel() -> MutexGuard<'static, FakeKernel> {
    KERNEL.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A shared reference to the live atomic word at `addr` for the fake's
/// reads. Both types are a single 4-byte cell at 4-byte alignment
/// (`core`'s `Atomic<u32>` storage is `u32`; `AtomicU32` is
/// `#[repr(transparent)]` over `UnsafeCell<u32>`), and the backend only
/// ever passes `&Atomic<u32>` addresses.
///
/// # Safety
///
/// `addr` must be a live, 4-aligned `Atomic<u32>` belonging to the caller.
unsafe fn word_at(addr: u64) -> &'static std::sync::atomic::AtomicU32 {
    // SAFETY: delegated to the caller's contract above.
    unsafe { &*(addr as *const std::sync::atomic::AtomicU32) }
}

/// Records a thread's exit exactly once and wakes every joiner/futex
/// waiter. Takes and releases the kernel lock itself — callers must not
/// hold it (std's mutex is not reentrant).
fn record_exit(tid: u32, code: i64) {
    {
        let mut fake = kernel();
        if let Some(t) = fake.threads.get_mut(&tid) {
            if t.state == State::Running {
                t.state = State::Exited;
                t.exit_code = code;
                t.reaped = t.detached;
            }
        }
    }
    CV.notify_all();
}

/// The sole host symbol referenced by the seam's cfg(reemplazo_harness)
/// arms. Five parameters: `a4` is the fourth register the real trampoline
/// carries in `r10`.
#[unsafe(no_mangle)]
pub extern "C" fn reemplazo_harness_syscall(nr: u64, a1: u64, a2: u64, a3: u64, a4: u64) -> i64 {
    let mut fake = kernel();
    fake.calls.push(Call { nr, a1, a2, a3, a4 });
    match nr {
        NR_YIELD => 0,
        NR_MMAP => memory::MEMORY.lock().unwrap().map(a1),
        NR_MUNMAP => {
            drop(fake);
            memory::munmap(a1, a2, &memory::stacks_in_use())
        }
        NR_CLOCK_MONOTONIC => fake.now_ns() as i64,
        // The clock harness owns `sleep`. Here it is what lets the other
        // threads go on, so it is long enough for a busy host to do that.
        NR_CLOCK_SLEEP => {
            drop(fake);
            std::thread::sleep(Duration::from_millis(20));
            0
        }
        NR_TLS_SET => {
            // Row 55: non-zero, 16-byte aligned, else EINVAL. A rejected
            // value records nothing (fail closed).
            if a1 == 0 || a1 % 16 != 0 {
                return -1;
            }
            let me = CURRENT_TID.with(|t| t.get());
            if let Some(t) = fake.threads.get_mut(&me) {
                t.tls = a1;
            }
            0
        }
        NR_THREAD_CREATE => {
            // Row 52's validation, in the kernel's order: tls, then
            // stack_top, then the entry, then the memory.
            if a4 == 0 || a4 % 16 != 0 {
                return -1;
            }
            if a3 == 0 || a3 % 16 != 0 {
                return -1;
            }
            if a1 == 0 {
                return -1;
            }
            let shared = memory::mapping(a4).is_some()
                && fake.threads.values().any(|t| t.state == State::Running && t.tls == a4);
            if shared {
                eprintln!("two threads on one stack");
                std::process::abort();
            }
            if let Some(errno) = fake.fail_create.take() {
                return errno;
            }
            if fake.live_count() > fake.frames / THREAD_FRAMES {
                return -11; // EAGAIN: no frames for its kernel stack
            }
            let tid = fake.next_tid;
            fake.next_tid = fake.next_tid.saturating_add(1);
            fake.threads.insert(
                tid,
                FakeThread {
                    state: State::Running,
                    exit_code: 0,
                    reaped: false,
                    detached: false,
                    tls: a4,
                    stack_top: a3,
                },
            );
            // SAFETY: `a1` is the entry the test passed to `thread_create`, a
            // function of exactly this signature; a `usize` has its size.
            let entry: extern "C" fn(usize) = unsafe { std::mem::transmute(a1 as usize) };
            let arg = a2;
            let spawned = std::thread::Builder::new().spawn(move || {
                CURRENT_TID.with(|t| t.set(tid));
                // `entry` is a safe `extern "C"` fn pointer; row 52
                // guarantees it names a user image address.
                entry(arg as usize);
                // The contract says `thread_exit` never returns. If an entry
                // returned anyway, close the thread so `join` cannot hang.
                record_exit(tid, 0);
                loop {
                    std::thread::park();
                }
            });
            if spawned.is_err() {
                fake.threads.remove(&tid);
                return -11; // EAGAIN: the host could not spawn
            }
            i64::from(tid)
        }
        NR_THREAD_JOIN => {
            let tid = a1 as u32;
            if a2 == 0 {
                return -2; // EFAULT: the 8-byte output pointer is refused
            }
            let me = CURRENT_TID.with(|t| t.get());
            if tid == me {
                return -1; // EINVAL: joining self is a guaranteed deadlock
            }
            match fake.threads.get(&tid) {
                None => return -1, // EINVAL: unknown tid
                Some(t) if t.reaped => return -1, // EINVAL: already reaped
                Some(t) if t.detached => return -1, // EINVAL: nobody joins it
                Some(_) => {}
            }
            if fake.threads.get(&tid).is_some_and(|t| t.state == State::Running) {
                // Park until the target exits (row 53: the target itself is
                // the runnable sibling, so no no-progress refusal applies).
                fake.joining.push(tid);
                loop {
                    fake = CV.wait(fake).unwrap_or_else(std::sync::PoisonError::into_inner);
                    match fake.threads.get(&tid) {
                        Some(t) if t.state == State::Exited => break,
                        Some(_) => {}
                        None => return -1,
                    }
                }
                fake.joining.retain(|joined| *joined != tid);
            }
            let Some(target) = fake.threads.get(&tid) else {
                return -1;
            };
            let code = target.exit_code;
            // Reap exactly once: the slot stays visible but marked reaped,
            // so a second join answers EINVAL (row 53's waitpid model).
            fake.threads.get_mut(&tid).expect("target exists").reaped = true;
            // SAFETY: `a2` is the backend's own live `i64` on its stack
            // frame; the null case was refused above.
            unsafe { (a2 as *mut i64).write(code) };
            0
        }
        NR_THREAD_DETACH => {
            let tid = a1 as u32;
            if fake.joining.contains(&tid) {
                return -1; // EINVAL: somebody is joining it
            }
            match fake.threads.get_mut(&tid) {
                Some(t) if !t.reaped => {
                    t.detached = true;
                    t.reaped = t.state == State::Exited;
                    0
                }
                _ => -1, // EINVAL: unknown, joined or gone
            }
        }
        NR_THREAD_EXIT => {
            let me = CURRENT_TID.with(|t| t.get());
            // Row 54 never returns to the calling thread: release the lock
            // first (std's mutex is not reentrant), record the exit, then
            // park the host thread forever — one leaked parked thread per
            // spawned test thread, bounded by the suite.
            let exit_takes = fake.exit_takes;
            drop(fake);
            std::thread::sleep(exit_takes);
            record_exit(me, a1 as i64);
            loop {
                std::thread::park();
            }
        }
        NR_FUTEX_WAIT => {
            if a1 == 0 {
                return -2; // EFAULT
            }
            let expected = a2 as u32;
            // Row 56: `a3` is relative, and the kernel adds its own reading.
            let deadline = if a3 == 0 { None } else { Some(fake.now_ns().saturating_add(a3)) };
            // Read-then-park under the same lock `futex_wake` takes, so a
            // wake can never slip between the value check and the park.
            // SAFETY: `a1` is the address of a live futex word the test owns.
            if unsafe { word_at(a1) }.load(Ordering::Relaxed) != expected {
                return 0; // the fast path: the value already changed
            }
            if deadline.is_none() && !fake.has_runnable_sibling() {
                // The no-progress rule (row 56): an infinite wait with no
                // other runnable context must never park. A finite wait is
                // legal even alone — the kernel sleeps on its own context.
                return -1;
            }
            let flag = Arc::new(AtomicBool::new(false));
            fake.waiters.push((a1, flag.clone()));
            let result = loop {
                // SAFETY: as above: the word is live while the wait lasts.
                if flag.load(Ordering::Relaxed)
                    || unsafe { word_at(a1) }.load(Ordering::Relaxed) != expected
                {
                    break 0i64;
                }
                match deadline {
                    None => {
                        fake = CV.wait(fake).unwrap_or_else(std::sync::PoisonError::into_inner);
                    }
                    Some(limit) => {
                        let now = fake.now_ns();
                        if now >= limit {
                            break -11; // EAGAIN: the deadline expired
                        }
                        let (next, _) = CV
                            .wait_timeout(fake, Duration::from_nanos(limit - now))
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        fake = next;
                    }
                }
            };
            fake.waiters.retain(|(_, f)| !Arc::ptr_eq(f, &flag));
            result
        }
        NR_FUTEX_WAKE => {
            if a1 == 0 {
                return -2; // EFAULT: a null address can never be a wake channel
            }
            if a2 == 0 {
                return -1; // EINVAL: count == 0
            }
            let count = a2 as usize;
            let mut woken = 0usize;
            fake.waiters.retain(|(addr, flag)| {
                if *addr == a1 && woken < count {
                    flag.store(true, Ordering::Release);
                    woken += 1;
                    false
                } else {
                    true
                }
            });
            CV.notify_all();
            woken as i64
        }
        other => panic!("fake kernel: unexpected syscall {other}"),
    }
}

/// Test helpers -----------------------------------------------------------

fn reset() {
    let mut fake = kernel();
    *fake = FakeKernel::new();
}

fn calls() -> Vec<Call> {
    kernel().calls.clone()
}

fn last_call(nr: u64) -> Call {
    calls().into_iter().rev().find(|c| c.nr == nr).unwrap_or_else(|| panic!("no syscall {nr}"))
}

fn fail_next_create(errno: i64) {
    kernel().fail_create = Some(errno);
}

/// A trivial thread entry for direct-seam tests: returns immediately, and
/// the fake closes the thread (exit code 0) on the way out.
extern "C" fn trivial_entry(_arg: usize) {}

/// Direct `thread_create` through the seam with contract-valid arguments
/// (used by the join-once and memory tests).
fn create_trivial() -> i64 {
    // SAFETY: the documented register shapes; the fake validates them
    // exactly as the kernel does. `trivial_entry` is a live host function,
    // `stack_top`/`tls` are 16-aligned non-zero user-shaped values.
    unsafe {
        reemplazo_syscall4(
            NR_THREAD_CREATE,
            trivial_entry as *const () as usize as u64,
            0,
            0x2_0000,
            0x1_0000,
        )
    }
}

/// Direct `thread_join` through the seam, returning `(errno, code)`.
fn join_tid(tid: u64) -> (i64, i64) {
    let mut code: i64 = -1;
    // SAFETY: `code_out` is this frame's own live i64.
    let result = unsafe { reemplazo_syscall3(NR_THREAD_JOIN, tid, (&mut code as *mut i64) as u64, 0) };
    (result, code)
}

fn syscall3(nr: u64, a1: u64, a2: u64, a3: u64) -> i64 {
    // SAFETY: raw register arguments; the fake validates every one.
    unsafe { reemplazo_syscall3(nr, a1, a2, a3) }
}

/// The destructor walk's witness: set by [`mark_dtor`] when the walk runs
/// it at thread exit.
static DTOR_RAN: AtomicBool = AtomicBool::new(false);

/// Tests ------------------------------------------------------------------

#[test]
fn thread_new_spawns_the_entry_and_records_the_contract() {
    reset();
    let ran = Arc::new(AtomicBool::new(false));
    let ran2 = ran.clone();
    let init = Box::new(thread::ThreadInit {
        rust_start: Box::new(move || {
            ran2.store(true, Ordering::SeqCst);
        }),
    });
    let started = Instant::now();
    // SAFETY: the closure satisfies upstream's spawn contract for this test.
    let thread = unsafe { thread_pal::Thread::new(64 * 1024, init) }
        .expect("thread_create must succeed");
    thread.join();
    assert!(started.elapsed() < Duration::from_secs(5), "join must not hang");
    assert!(ran.load(Ordering::SeqCst), "rust_start must run on the new thread");
    let call = last_call(NR_THREAD_CREATE);
    assert_ne!(call.a1, 0, "the entry must reach the kernel");
    assert_ne!(call.a4, 0, "tls must reach the kernel through the fourth register (r10)");
    assert_eq!(call.a4 % 16, 0, "tls must be 16-byte aligned");
    assert_eq!(call.a3 % 16, 0, "stack_top must be 16-byte aligned");
    // The layout contract: the TLS block starts where the stack ends, so that
    // an overflow, which goes down, does not reach it.
    assert_eq!(call.a3, call.a4, "the TLS block is right above the stack");
    let fake = kernel();
    let spawned = fake
        .threads
        .values()
        .find(|t| t.reaped)
        .expect("join must have reaped exactly the spawned thread");
    assert_eq!(spawned.stack_top, call.a3, "the recorded stack_top must be the one passed");
    assert_eq!(spawned.tls, call.a4, "the recorded tls must be the one passed");
}

#[test]
fn thread_new_failure_drops_the_closure_and_maps_errno() {
    reset();
    fail_next_create(-11); // EAGAIN: no memory for its kernel stack
    let ran = Arc::new(AtomicBool::new(false));
    let ran2 = ran.clone();
    let dropped = Arc::new(AtomicUsize::new(0));
    let dropped2 = dropped.clone();
    struct Dropped(Arc<AtomicUsize>);
    impl Drop for Dropped {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
    let guard = Dropped(dropped2);
    let init = Box::new(thread::ThreadInit {
        rust_start: Box::new(move || {
            let _ = &guard;
            ran2.store(true, Ordering::SeqCst);
        }),
    });
    // SAFETY: the closure satisfies upstream's spawn contract for this test.
    let error = match unsafe { thread_pal::Thread::new(64 * 1024, init) } {
        Ok(_) => panic!("a failed thread_create must not produce a Thread"),
        Err(error) => error,
    };
    assert_eq!(error.raw_os_error(), Some(-11), "the kernel's errno must map verbatim");
    assert!(!ran.load(Ordering::SeqCst), "the closure must never run on the caller's thread");
    assert_eq!(
        dropped.load(Ordering::SeqCst),
        1,
        "the boxed ThreadInit (and its closure) must be dropped, not leaked"
    );
}

#[test]
fn thread_join_blocks_until_the_target_exits() {
    reset();
    static GATE: LazyLock<(Mutex<bool>, Condvar)> =
        LazyLock::new(|| (Mutex::new(false), Condvar::new()));
    static FINISHED: AtomicBool = AtomicBool::new(false);
    FINISHED.store(false, Ordering::SeqCst);
    *GATE.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = false;

    let init_gated = Box::new(thread::ThreadInit {
        rust_start: Box::new(|| {
            let mut open = GATE.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            while !*open {
                open = GATE.1.wait(open).unwrap_or_else(std::sync::PoisonError::into_inner);
            }
            FINISHED.store(true, Ordering::SeqCst);
        }),
    });
    let init_releaser = Box::new(thread::ThreadInit {
        rust_start: Box::new(|| {
            std::thread::sleep(Duration::from_millis(30));
            *GATE.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = true;
            GATE.1.notify_all();
        }),
    });
    // SAFETY: both closures satisfy upstream's spawn contract for this test.
    let gated = unsafe { thread_pal::Thread::new(64 * 1024, init_gated) }
        .expect("gated thread");
    let _releaser = unsafe { thread_pal::Thread::new(64 * 1024, init_releaser) }
        .expect("releaser thread");
    gated.join();
    assert!(
        FINISHED.load(Ordering::SeqCst),
        "join must not return before the target finished (the join-before-exit contract)"
    );
    _releaser.join();
}

#[test]
fn thread_join_refuses_a_second_join_and_self_join() {
    reset();
    let tid = create_trivial();
    assert!(tid > 0, "thread_create must return a positive tid (main is 0)");
    let (first, code) = join_tid(tid as u64);
    assert_eq!(first, 0, "the first join must succeed");
    assert_eq!(code, 0, "the trivial entry exits with code 0");
    let (second, _) = join_tid(tid as u64);
    assert_eq!(second, -1, "a reaped tid must be refused: join reaps exactly once");
    let (self_join, _) = join_tid(0);
    assert_eq!(self_join, -1, "joining the calling thread must be refused");
}

#[test]
fn thread_create_contract_rejects_malformed_arguments_and_is_eagain_without_memory() {
    reset();
    kernel().frames = 4 * THREAD_FRAMES - 1;
    // SAFETY: deliberately malformed register shapes; the fake refuses them
    // with EINVAL before touching any state.
    let zero_tls = unsafe {
        reemplazo_syscall4(
            NR_THREAD_CREATE,
            trivial_entry as *const () as usize as u64,
            0,
            0x2_0000,
            0, // tls must be non-zero
        )
    };
    assert_eq!(zero_tls, -1, "a zero tls must be EINVAL");
    // SAFETY: the kernel checks the stack before it touches memory and refuses
    // a misaligned one with an errno; the test expects that refusal.
    let misaligned_stack = unsafe {
        reemplazo_syscall4(
            NR_THREAD_CREATE,
            trivial_entry as *const () as usize as u64,
            0,
            0x2_0008, // not 16-byte aligned
            0x1_0000,
        )
    };
    assert_eq!(misaligned_stack, -1, "a misaligned stack_top must be EINVAL");
    assert_eq!(
        kernel().threads.len(),
        1,
        "a refused create must leave only main behind"
    );

    let a = create_trivial();
    let b = create_trivial();
    let c = create_trivial();
    assert!(a > 0 && b > 0 && c > 0, "there is memory for three siblings");
    let d = create_trivial();
    assert_eq!(d, -11, "without memory for a fourth it is EAGAIN");
    for tid in [a, b, c] {
        let (result, _) = join_tid(tid as u64);
        assert_eq!(result, 0, "every created sibling must be joinable");
    }
    let e = create_trivial();
    assert!(e > 0, "a reaped thread leaves its memory");
    let (result, _) = join_tid(e as u64);
    assert_eq!(result, 0);
}

#[test]
fn thread_exit_runs_registered_tls_dtors_and_thread_cleanup() {
    reset();
    DTOR_RAN.store(false, Ordering::SeqCst);
    let key = LazyKey::new(Some(mark_dtor));
    let claimed = key.force();
    // Main holds a value under the same key: the child's walk must not see it.
    // SAFETY: this test's own key.
    unsafe { set(claimed, 0x9000 as *mut u8) };
    let cleanup_before = rt::count();

    let init = Box::new(thread::ThreadInit {
        rust_start: Box::new(move || {
            // SAFETY: the key was forced by the spawning thread; the slot
            // index is process-global and this thread's table is its own.
            unsafe { set(claimed, 0xA000 as *mut u8) };
        }),
    });
    // SAFETY: the closure satisfies upstream's spawn contract for this test.
    let thread = unsafe { thread_pal::Thread::new(64 * 1024, init) }.expect("thread_create");
    thread.join();
    assert!(DTOR_RAN.load(Ordering::SeqCst), "thread_exit must run the spawned thread's TLS destructor");
    assert!(
        rt::count() > cleanup_before,
        "the trampoline must run rt::thread_cleanup after the walk"
    );
    // SAFETY: this test's own key; the child's table is gone with its thread.
    assert_eq!(
        unsafe { get(claimed) },
        0x9000 as *mut u8,
        "per-thread tables: a child's exit must not destroy main's value"
    );
    // SAFETY: make the main slot inert for every later walk.
    unsafe { set(claimed, core::ptr::null_mut()) };
}

#[test]
fn per_thread_keys_let_a_second_identity_set_current() {
    reset();
    // As std's runtime does on the main thread before any spawn.
    current::set_current(0x1000).expect("the main identity must publish");
    assert_eq!(current::value(), 0x1000);

    let observed = Arc::new(AtomicUsize::new(usize::MAX));
    let observed2 = observed.clone();
    let init = Box::new(thread::ThreadInit {
        rust_start: Box::new(move || {
            // std's `ThreadInit::init` calls exactly this on the new thread.
            let result = current::set_current(0x2000);
            observed2.store(
                if result.is_ok() { current::value() } else { usize::MAX },
                Ordering::SeqCst,
            );
        }),
    });
    // SAFETY: the closure satisfies upstream's spawn contract for this test.
    let thread =
        unsafe { thread_pal::Thread::new(64 * 1024, init) }.expect("thread_create must succeed");
    thread.join();
    assert_eq!(
        observed.load(Ordering::SeqCst),
        0x2000,
        "the spawned thread must install its own identity, not see main's \
         (the process-local key bug aborted here)"
    );
    assert_eq!(
        current::value(),
        0x1000,
        "per-thread tables: main's identity must survive the child's set_current"
    );
}

/// The registered destructor: flips the flag the test above asserts.
unsafe extern "C" fn mark_dtor(_value: *mut u8) {
    DTOR_RAN.store(true, Ordering::SeqCst);
}

#[test]
fn tls_set_validates_the_base_and_records_it() {
    reset();
    assert_eq!(syscall3(NR_TLS_SET, 0, 0, 0), -1, "a zero base must be EINVAL");
    assert_eq!(syscall3(NR_TLS_SET, 8, 0, 0), -1, "a misaligned base must be EINVAL");
    assert_eq!(
        syscall3(NR_TLS_SET, 0x4_0000, 0, 0),
        0,
        "a 16-aligned non-zero base must be accepted"
    );
    let fake = kernel();
    let main = fake.threads.get(&0).expect("main exists");
    assert_eq!(main.tls, 0x4_0000, "the accepted base must be recorded");
}

#[test]
fn futex_wait_returns_immediately_when_the_value_differs() {
    reset();
    let word = std::sync::atomic::Atomic::<u32>::new(7);
    let started = Instant::now();
    let woken = futex_pal::futex_wait(&word, 3, Some(Duration::from_secs(1)));
    let elapsed = started.elapsed();
    assert!(woken, "a value mismatch is the fast path: woken-or-changed is true");
    assert!(
        elapsed < Duration::from_millis(500),
        "the fast path must not park (elapsed {elapsed:?})"
    );
}

#[test]
fn futex_wait_times_out_on_the_deadline() {
    reset();
    let word = std::sync::atomic::Atomic::<u32>::new(0);
    let started = Instant::now();
    let woken = futex_pal::futex_wait(&word, 0, Some(Duration::from_millis(60)));
    let elapsed = started.elapsed();
    assert!(!woken, "an unwoken wait must time out (EAGAIN maps to false)");
    assert!(elapsed >= Duration::from_millis(50), "the deadline must be honored (elapsed {elapsed:?})");
    assert!(elapsed < Duration::from_secs(3), "the wait must stay bounded (elapsed {elapsed:?})");
}

/// A machine that has been up for a while: a backend that passes a clock
/// reading instead of a duration waits for the whole uptime as well.
#[test]
fn futex_wait_timeout_does_not_grow_with_the_uptime() {
    const UPTIME: Duration = Duration::from_secs(3);
    reset();
    kernel().start = Instant::now().checked_sub(UPTIME).expect("the host is up for longer");
    let word = std::sync::atomic::Atomic::<u32>::new(0);
    let started = Instant::now();
    let woken = futex_pal::futex_wait(&word, 0, Some(Duration::from_millis(60)));
    let elapsed = started.elapsed();
    assert!(!woken, "an unwoken wait must time out");
    assert!(elapsed >= Duration::from_millis(60), "the wait ended early (elapsed {elapsed:?})");
    assert!(elapsed < UPTIME / 2, "the uptime was added to the timeout (elapsed {elapsed:?})");
    assert_eq!(last_call(NR_FUTEX_WAIT).a3, 60_000_000, "timeout_ns is the duration itself");
}

/// `timeout_ns == 0` is the kernel's "no deadline", so a zero timeout must
/// not reach it as 0.
#[test]
fn futex_wait_with_a_zero_timeout_expires() {
    reset();
    let word = std::sync::atomic::Atomic::<u32>::new(0);
    assert!(!futex_pal::futex_wait(&word, 0, Some(Duration::ZERO)), "a zero timeout expires");
    assert!(futex_pal::futex_wait(&word, 1, Some(Duration::ZERO)), "a changed value is not one");
}

#[test]
fn futex_wake_wakes_one_waiter() {
    reset();
    let word = Arc::new(std::sync::atomic::Atomic::<u32>::new(0));
    let waiter_word = Arc::clone(&word);
    let waiter = std::thread::spawn(move || {
        futex_pal::futex_wait(&waiter_word, 0, Some(Duration::from_secs(3)))
    });
    std::thread::sleep(Duration::from_millis(50)); // let the waiter park
    let woken = futex_pal::futex_wake(&word);
    assert!(woken, "futex_wake must report a woken thread");
    let result = waiter.join().expect("waiter must not panic");
    assert!(result, "the waiter must return true after the wake");
    let call = last_call(NR_FUTEX_WAKE);
    assert_eq!(call.a2, 1, "the single-wake count must reach the kernel");
}

#[test]
fn futex_wake_all_wakes_every_waiter() {
    reset();
    let word = Arc::new(std::sync::atomic::Atomic::<u32>::new(0));
    let mut waiters = Vec::new();
    for _ in 0..2 {
        let waiter_word = Arc::clone(&word);
        waiters.push(std::thread::spawn(move || {
            futex_pal::futex_wait(&waiter_word, 0, Some(Duration::from_secs(3)))
        }));
    }
    std::thread::sleep(Duration::from_millis(50));
    futex_pal::futex_wake_all(&word);
    for waiter in waiters {
        assert!(waiter.join().expect("waiter must not panic"), "every waiter must wake");
    }
    let call = last_call(NR_FUTEX_WAKE);
    assert_eq!(call.a2, u64::from(u32::MAX), "wake-all must pass u32::MAX as the count");
}

#[test]
fn futex_wake_refuses_count_zero_and_a_null_address() {
    reset();
    let word = std::sync::atomic::Atomic::<u32>::new(0);
    let addr = &word as *const _ as u64;
    // The contract tests drive the seam directly: the backend aborts on a
    // negative return (fail closed), which is asserted elsewhere.
    assert_eq!(syscall3(NR_FUTEX_WAKE, addr, 0, 0), -1, "count == 0 must be EINVAL");
    assert_eq!(syscall3(NR_FUTEX_WAKE, addr, 1, 0), 0, "wake with no waiters returns 0");
    assert_eq!(syscall3(NR_FUTEX_WAIT, 0, 0, 0), -2, "a null uaddr must be EFAULT");
}

#[test]
fn futex_infinite_wait_without_a_sibling_is_refused() {
    reset();
    let word = std::sync::atomic::Atomic::<u32>::new(0);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        futex_pal::futex_wait(&word, 0, None)
    }));
    assert!(result.is_err(), "an infinite wait with no sibling must abort loudly (EINVAL)");
    assert!(
        kernel().waiters.is_empty(),
        "the refusal must happen before any park (the no-progress rule)"
    );
}

#[test]
fn yield_now_dispatches_the_kernel_yield_and_parallelism_is_one() {
    reset();
    thread_pal::yield_now();
    let call = last_call(NR_YIELD);
    assert_eq!(call.nr, 2, "yield must dispatch the kernel's yield number");
    assert_eq!(
        thread_pal::available_parallelism().expect("single-core parallelism is known").get(),
        1,
        "the kernel is single-core: reporting more would size pools for parallelism that does not exist"
    );
    assert_eq!(
        thread_pal::DEFAULT_MIN_STACK_SIZE,
        64 * 1024,
        "the default stack is the unsupported 64 KiB the page budget derives from"
    );
}

/// How many threads there is memory for, where a test runs out of it.
const FEW: usize = 3;
/// Several times that, one after the other.
const DETACHED_SPAWNS: usize = 4 * FEW;
/// How long a test waits for another thread before it fails.
const PATIENCE: Duration = Duration::from_secs(5);

fn until(what: &str, done: impl Fn() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < PATIENCE, "{what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn spawn_pal(run: impl FnOnce() + Send + 'static) -> io::Result<thread_pal::Thread> {
    let init = Box::new(thread::ThreadInit { rust_start: Box::new(run) });
    // SAFETY: the closure owns everything that it uses.
    unsafe { thread_pal::Thread::new(64 * 1024, init) }
}

fn only_main_is_left() -> bool {
    kernel().live_count() == 1
}

/// Once every detached thread is gone, the next spawn releases all their stacks.
/// The backend's list outlives a test, so each one that detaches ends with this.
fn no_stack_is_left() {
    until("a detached thread kept its place", only_main_is_left);
    spawn_pal(|| ()).expect("there is room").join();
    assert_eq!(memory::mappings(), 0, "the stack of a detached thread leaked");
}

/// A thread that runs until its gate opens, and its FS base.
fn gated(stack: usize, open: &Arc<AtomicBool>) -> (thread_pal::Thread, u64) {
    let open_there = Arc::clone(open);
    let run = move || {
        while !open_there.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let init = Box::new(thread::ThreadInit { rust_start: Box::new(run) });
    // SAFETY: the closure owns everything that it uses.
    let handle = unsafe { thread_pal::Thread::new(stack, init) }.expect("spawn");
    (handle, last_call(NR_THREAD_CREATE).a4)
}

/// The page below the mapping that `tls` is in belongs to nobody, and the stack
/// in it has at least `usable` bytes.
fn assert_guarded(tls: u64, usable: usize) {
    let stack = memory::mapping(tls).expect("the stack of a running thread is mapped");
    assert!(tls as usize - stack.start >= usable, "the stack is too small");
    assert!(stack.end - tls as usize >= 4096, "the TLS block does not fit");
    let below = stack.start as u64 - 1;
    assert_eq!(memory::mapping(below), None, "something is mapped right below a stack");
    assert_eq!(memory::mapping(below - 4095), None, "the guard is less than a page");
}

#[test]
fn nothing_is_mapped_below_a_stack() {
    reset();
    let open = Arc::new(AtomicBool::new(false));
    // All at once, so that each has another one's mapping close below it.
    let sizes = [1, 64 * 1024, 128 * 1024];
    let threads = sizes.map(|size| (gated(size, &open), size));
    // What is mapped later does not get there either.
    let later = syscall3(NR_MMAP, 4096, 0, 0);
    assert!(later > 0);
    for ((_, tls), size) in &threads {
        assert_guarded(*tls, *size);
    }
    open.store(true, Ordering::SeqCst);
    for ((handle, _), _) in threads {
        handle.join();
    }
    assert_eq!(syscall3(NR_MUNMAP, later as u64, 4096, 0), 0);
    assert_eq!(memory::mappings(), 0, "a stack leaked");
}

/// Map single pages until there are addresses for `left` stacks of `spawn_pal`
/// only, and give those of the pages.
fn map_all_but(left: usize) -> Vec<u64> {
    let mut pages = Vec::new();
    loop {
        match syscall3(NR_MMAP, 4096, 0, 0) {
            -12 => break,
            page => pages.push(page as u64),
        }
    }
    // A stack has a page for the TLS block and a guard. The last pages, with the
    // guard of each, give their addresses.
    let addresses = left * (64 * 1024 + 2 * 4096);
    let kept = pages.len() - addresses.div_ceil(2 * 4096);
    unmap_pages(&pages.split_off(kept));
    pages
}

fn unmap_pages(pages: &[u64]) {
    for &page in pages {
        assert_eq!(syscall3(NR_MUNMAP, page, 4096, 0), 0);
    }
}

/// The addresses of a thread that ended are given out again, right between the
/// stacks of others. Their guards stay.
#[test]
fn what_takes_the_place_of_an_ended_thread_leaves_the_guards() {
    reset();
    let (open, open_middle) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(true)));
    let (below, below_tls) = gated(64 * 1024, &open);
    let (middle, middle_tls) = gated(64 * 1024, &open_middle);
    let (above, above_tls) = gated(64 * 1024, &open);
    let place = memory::mapping(middle_tls).expect("mapped");
    middle.join();
    let pages = map_all_but(0);
    assert!(pages.iter().any(|&page| place.contains(&(page as usize))), "its place is used");
    for tls in [below_tls, above_tls] {
        assert_guarded(tls, 64 * 1024);
    }
    unmap_pages(&pages);
    open.store(true, Ordering::SeqCst);
    [below, above].into_iter().for_each(thread_pal::Thread::join);
    assert_eq!(memory::mappings(), 0);
}

/// Issue #66: many more than the four that a process could have, all running at
/// once, and as many again once they have ended.
#[test]
fn a_process_has_many_threads_at_once() {
    const MANY: usize = 30;
    reset();
    let mut highest = None;
    for round in 1..=3 {
        let open = Arc::new(AtomicBool::new(false));
        let threads: Vec<_> = (0..MANY).map(|_| gated(64 * 1024, &open)).collect();
        assert_eq!(memory::stacks_in_use().len(), MANY);
        for (_, tls) in &threads {
            assert_guarded(*tls, 64 * 1024);
        }
        open.store(true, Ordering::SeqCst);
        for (handle, _) in threads {
            handle.join();
        }
        assert_eq!(memory::mappings(), 0, "round {round}: a stack leaked");
        let now = memory::highest();
        assert_eq!(*highest.get_or_insert(now), now, "round {round}: new addresses");
    }
}

/// A program can start threads for as long as it runs.
#[test]
fn stacks_of_ended_threads_are_used_again() {
    reset();
    let sizes = [96 * 1024 - 4096, 1, 64 * 1024];
    // In 8 MiB of addresses, more than 200 MiB of stacks.
    for round in 0..1500 {
        let open = Arc::new(AtomicBool::new(true));
        let size = sizes[round % sizes.len()];
        let (handle, tls) = gated(size, &open);
        assert!(tls as usize - memory::mapping(tls).expect("mapped").start >= size);
        handle.join();
        assert_eq!(memory::mappings(), 0, "the stack of a joined thread is still mapped");
        kernel().calls.clear();
    }
}

#[test]
fn a_stack_without_memory_is_enomem() {
    reset();
    let before = memory::mappings();
    for size in [512 << 20, usize::MAX] {
        let init = Box::new(thread::ThreadInit { rust_start: Box::new(|| ()) });
        // SAFETY: the closure uses nothing.
        let refused = unsafe { thread_pal::Thread::new(size, init) }.map(drop);
        assert_eq!(refused.expect_err("too large").raw_os_error(), Some(-12));
    }
    assert_eq!(memory::mappings(), before, "a refused stack left its guard mapped");
}

#[test]
fn detached_threads_give_back_their_place_and_their_stack() {
    reset();
    let ran = Arc::new(AtomicUsize::new(0));
    for spawned in 1..=DETACHED_SPAWNS {
        let ran_there = Arc::clone(&ran);
        let handle = spawn_pal(move || {
            ran_there.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap_or_else(|e| panic!("spawn {spawned} without a join: {e}"));
        // Half of them end before their handle is dropped.
        if spawned % 2 == 0 {
            until("the thread did not end", || {
                kernel().threads[&(spawned as u32)].state == State::Exited
            });
        }
        drop(handle);
        until("the detached thread did not run", || ran.load(Ordering::SeqCst) == spawned);
        // It and those before it may be about to end still.
        assert!(memory::mappings() <= FEW + 1, "the stacks of detached threads add up");
    }
    no_stack_is_left();
}

/// What `thread::scope` does with handles that nobody joins: it goes on when the
/// last closure is over, which is before that thread has ended. There is room for
/// the threads of one scope only.
fn repeat_a_scope_without_joins() {
    kernel().exit_takes = Duration::from_millis(5);
    for round in 0..DETACHED_SPAWNS {
        let running = Arc::new(AtomicUsize::new(FEW));
        for _ in 0..FEW {
            let running_there = Arc::clone(&running);
            let handle = spawn_pal(move || {
                running_there.fetch_sub(1, Ordering::SeqCst);
            });
            drop(handle.unwrap_or_else(|e| panic!("round {round}: {e}")));
        }
        until("the scope did not end", || running.load(Ordering::SeqCst) == 0);
    }
}

#[test]
fn a_scope_without_joins_can_be_repeated() {
    reset();
    kernel().frames = FEW * THREAD_FRAMES;
    repeat_a_scope_without_joins();
    no_stack_is_left();
}

#[test]
fn a_spawn_waits_for_the_stack_of_a_detached_thread() {
    reset();
    let pages = map_all_but(FEW);
    repeat_a_scope_without_joins();
    until("a detached thread did not end", only_main_is_left);
    unmap_pages(&pages);
    no_stack_is_left();
}

/// Detached threads that go on, as many as there is room for, and one more, which
/// is refused with `errno`.
fn detached_threads_until(errno: i32) {
    let open = Arc::new(AtomicBool::new(false));
    for _ in 0..FEW {
        let open_there = Arc::clone(&open);
        let handle = spawn_pal(move || {
            while !open_there.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        drop(handle.expect("there is room"));
    }
    let refused = spawn_pal(|| ()).map(drop).expect_err("there is no more room");
    assert_eq!(refused.raw_os_error(), Some(errno));
    assert_eq!(memory::stacks_in_use().len(), FEW, "a stack for each that runs");
    open.store(true, Ordering::SeqCst);
    until("a detached thread did not end", only_main_is_left);
}

#[test]
fn a_running_detached_thread_keeps_its_stack_and_its_place() {
    reset();
    kernel().frames = FEW * THREAD_FRAMES;
    detached_threads_until(-11); // EAGAIN: no memory for a kernel stack
    no_stack_is_left();
    let pages = map_all_but(FEW);
    detached_threads_until(-12); // ENOMEM: no addresses for the stack
    unmap_pages(&pages);
    no_stack_is_left();
}

#[test]
fn thread_detach_contract() {
    reset();
    let detach = |tid: i64| syscall3(NR_THREAD_DETACH, tid as u64, 0, 0);
    assert_eq!(detach(99), -1, "an unknown tid is EINVAL");

    let joined = create_trivial();
    assert_eq!(join_tid(joined as u64).0, 0);
    assert_eq!(detach(joined), -1, "a joined tid is EINVAL");

    kernel().exit_takes = Duration::from_millis(100);
    let open = Arc::new(AtomicBool::new(false));
    let gated = || {
        let open_there = Arc::clone(&open);
        spawn_pal(move || {
            while !open_there.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
        })
        .expect("there is room")
    };
    // Tids are given in order.
    let (waited_for, detached) = (joined + 1, joined + 2);
    let handle = gated();
    let joiner = std::thread::spawn(move || handle.join());
    until("nobody joins", || kernel().joining.contains(&(waited_for as u32)));
    assert_eq!(detach(waited_for), -1, "a tid that somebody joins is EINVAL");

    drop(gated());
    assert_eq!(detach(detached), 0, "again while it runs is 0");
    assert_eq!(join_tid(detached as u64).0, -1, "nobody joins a detached thread");
    open.store(true, Ordering::SeqCst);
    joiner.join().expect("the join ends");
    until("the detached thread did not end", only_main_is_left);
    assert_eq!(detach(detached), -1, "once it is gone it is EINVAL");
    no_stack_is_left();
}

/// Keys past the fixed table keep one value per thread, as the fixed ones do,
/// and a destructor past it runs at its thread's exit (operator decision,
/// 2026-12-31: keys are dynamic, not capped at 256).
#[test]
fn keys_past_the_fixed_table_keep_their_values_per_thread() {
    reset();
    // 300 claims put at least 44 keys past the fixed 256, whatever was claimed
    // before this test.
    let keys: Vec<LazyKey> = (0..300).map(|_| LazyKey::new(None)).collect();
    let slots: Vec<_> = keys.iter().map(|key| key.force()).collect();
    for (index, slot) in slots.iter().enumerate() {
        // SAFETY: `slot` came from `LazyKey::force` on this test's own keys.
        unsafe { set(*slot, (0x1000 + index) as *mut u8) };
    }

    let observed = Arc::new(AtomicUsize::new(0));
    let observed2 = observed.clone();
    let child_slots = slots.clone();
    let init = Box::new(thread::ThreadInit {
        rust_start: Box::new(move || {
            let mut ok = true;
            for (index, slot) in child_slots.iter().enumerate() {
                // SAFETY: as above; this thread's table starts empty.
                ok &= unsafe { get(*slot) }.is_null();
                unsafe { set(*slot, (0x2000 + index) as *mut u8) };
            }
            for (index, slot) in child_slots.iter().enumerate() {
                // SAFETY: as above.
                ok &= unsafe { get(*slot) } == (0x2000 + index) as *mut u8;
            }
            observed2.store(usize::from(ok), Ordering::SeqCst);
        }),
    });
    // SAFETY: the closure satisfies upstream's spawn contract for this test.
    let thread =
        unsafe { thread_pal::Thread::new(64 * 1024, init) }.expect("thread_create must succeed");
    thread.join();
    assert_eq!(
        observed.load(Ordering::SeqCst),
        1,
        "the child must start with no value past the fixed table and keep its own"
    );
    for (index, slot) in slots.iter().enumerate() {
        // SAFETY: as above; main's table is not the child's.
        assert_eq!(
            unsafe { get(*slot) },
            (0x1000 + index) as *mut u8,
            "main's value under key {index} must survive the child's writes"
        );
    }

    // A destructor past the fixed table runs when its thread ends.
    DTOR_RAN.store(false, Ordering::SeqCst);
    let dtor_key = LazyKey::new(Some(mark_dtor));
    let dtor_slot = dtor_key.force();
    let init = Box::new(thread::ThreadInit {
        rust_start: Box::new(move || {
            // SAFETY: `dtor_slot` came from `LazyKey::force` above.
            unsafe { set(dtor_slot, 0x3000 as *mut u8) };
        }),
    });
    // SAFETY: as above.
    let thread =
        unsafe { thread_pal::Thread::new(64 * 1024, init) }.expect("thread_create must succeed");
    thread.join();
    assert!(
        DTOR_RAN.load(Ordering::SeqCst),
        "a destructor past the fixed table must run at its thread's exit"
    );
}
