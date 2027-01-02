//! D6 + UAL-8: two-context preemptive scheduling, TLS, futex, and join proof.
//!
//! Main and the worker first spin without syscalls. Only a PIT-driven thread
//! switch can let the worker publish STAGE and then let main observe it. The
//! second half uses a futex handoff, join-once, and the finite/no-progress
//! timeout paths. Every spin is bounded so a broken scheduler fails the lane
//! instead of hanging it. Before that, the kernel is asked about the guard below
//! the stacks of `userlib::ThreadStack` (issue #78).

use userlib as sys;

use super::{die, expect};

const STACK_BYTES: usize = 64 * 1024;
const TLS_BYTES: usize = 4096;
const PAGE: u64 = 4096;
const MAX_SPINS: u32 = 50_000_000;
const MAIN_MARK: u64 = 0x4d41_494e_5f54_4c53;
const WORKER_MARK: u64 = 0x574f_524b_4552_4c53;
const FUTEX_VALUE: u32 = 0x5eed_1234;
const WORKER_EXIT: i64 = 73;

const STAGE: usize = 0;
const STOP: usize = 1;
const WORD: usize = 2;
const STAGE_EMPTY: u32 = 0;
const STAGE_STARTED: u32 = 1;
const STAGE_HANDOFF: u32 = 2;
const STAGE_TLS_ERROR: u32 = 0xdead_0001;
const STAGE_SPIN_ERROR: u32 = 0xdead_0002;

// One nonzero member keeps the whole object in .data, not .bss. Threads use
// volatile raw accesses; no overlapping Rust references are manufactured.
static mut SHARED: [u32; 3] = [1, 0, 0];

fn cell(index: usize) -> *mut u32 {
    // SAFETY: all callers use one of the three constants above. The resulting
    // raw pointer is used only for volatile reads/writes or futex validation.
    unsafe { core::ptr::addr_of_mut!(SHARED).cast::<u32>().add(index) }
}

fn read(index: usize) -> u32 {
    // SAFETY: `cell` is in bounds and the shared word is plain u32 storage.
    unsafe { core::ptr::read_volatile(cell(index)) }
}

fn write(index: usize, value: u32) {
    // SAFETY: `cell` is in bounds and writable for the whole process lifetime.
    unsafe { core::ptr::write_volatile(cell(index), value) };
}

fn fs_slot() -> u64 {
    let value: u64;
    // SAFETY: this reads eight bytes at FS:0. The selected thread's base was
    // installed by the kernel and names one live 4 KiB mapping owned by it.
    unsafe {
        core::arch::asm!(
            "mov {}, qword ptr fs:[0]",
            out(reg) value,
            options(nostack, preserves_flags, readonly)
        )
    };
    value
}

extern "C" fn worker(tls_base: u64) -> ! {
    if fs_slot() != WORKER_MARK {
        write(STAGE, STAGE_TLS_ERROR);
        let _ = sys::futex_wake(cell(WORD), 1);
        sys::thread_exit(90);
    }
    // The pointer is passed only to cross-check the base used by this proof;
    // FS:0 itself is the load-bearing observation above.
    if tls_base == 0 {
        sys::thread_exit(91);
    }
    write(STAGE, STAGE_STARTED);

    // No syscall in this loop: main can set STOP only if the tick preempts us.
    let mut spins = 0u32;
    while read(STOP) == 0 && spins < MAX_SPINS {
        core::hint::spin_loop();
        spins = spins.saturating_add(1);
    }
    if read(STOP) == 0 {
        write(STAGE, STAGE_SPIN_ERROR);
        let _ = sys::futex_wake(cell(WORD), 1);
        sys::thread_exit(92);
    }

    write(WORD, FUTEX_VALUE);
    write(STAGE, STAGE_HANDOFF);
    let _ = sys::futex_wake(cell(WORD), 1);
    sys::thread_exit(WORKER_EXIT);
}

extern "C" fn ends_soon(_: u64) -> ! {
    let _ = sys::clock_sleep_until(sys::clock_monotonic_ns().saturating_add(50_000_000));
    sys::thread_exit(0)
}

extern "C" fn joins_and_wakes(tid: u64) -> ! {
    let mut code = -1i64;
    let joined = sys::thread_join(tid as u32, &mut code);
    write(
        STAGE,
        if joined == 0 {
            STAGE_HANDOFF
        } else {
            STAGE_EMPTY
        },
    );
    write(WORD, FUTEX_VALUE);
    let _ = sys::futex_wake(cell(WORD), 1);
    sys::thread_exit(0)
}

/// One thread joins another, and main waits without a limit for the first of
/// them. The end of the other wakes both, main first, which slept first: the one
/// that joined can go on then, so main must sleep again and not give up.
fn prove_an_end_wakes_who_can_go_on() {
    let start = |entry: extern "C" fn(u64) -> !, arg: u64| {
        let stack = new_stack();
        let tid = stack.start(entry, arg);
        expect(tid > 0, b"waiter thread refused");
        (tid as u32, stack)
    };
    write(STAGE, STAGE_EMPTY);
    write(WORD, 0);
    let (ends, ends_stack) = start(ends_soon, 0);
    let (joins, joins_stack) = start(joins_and_wakes, u64::from(ends));
    expect(
        sys::futex_wait(cell(WORD), 0, 0) == 0,
        b"futex wait gave up beside a thread that could go on",
    );
    expect(read(WORD) == FUTEX_VALUE, b"futex wait ended early");
    expect(read(STAGE) == STAGE_HANDOFF, b"join beside a futex wait");
    let mut code = -1i64;
    expect(
        sys::thread_join(joins, &mut code) == 0 && code == 0,
        b"waiter join",
    );
    for stack in [ends_stack, joins_stack] {
        expect(stack.release() == 0, b"waiter unmap");
    }
}

pub(super) fn new_stack() -> sys::ThreadStack {
    match sys::ThreadStack::new(STACK_BYTES) {
        Ok(stack) => stack,
        Err(_) => die(b"thread stack mapping refused"),
    }
}

/// Is the page at `page` mapped? The kernel checks the address of a futex, and
/// nobody waits at one of these, so nothing is touched or woken.
fn is_mapped(page: u64) -> bool {
    let woken = sys::futex_wake(page as *const u32, 1);
    expect(woken == 0 || woken == sys::EFAULT, b"stack guard probe");
    woken == 0
}

/// Below each of two stacks that live at one time there is a page that is not
/// mapped, and all of the stack and its TLS block is.
fn prove_the_guard_below_a_stack() {
    let stacks = [new_stack(), new_stack()];
    for stack in &stacks {
        expect(!is_mapped(stack.base() - PAGE), b"no guard below a stack");
        let end = stack.tls() as u64 + sys::ThreadStack::TLS_BYTES as u64;
        let mut page = stack.base();
        while page < end {
            expect(is_mapped(page), b"a hole in a thread stack");
            page += PAGE;
        }
    }
    for stack in stacks {
        expect(stack.release() == 0, b"guarded stack unmap");
    }
}

pub fn prove() {
    expect(sys::tls_set(0) == sys::EINVAL, b"zero TLS base accepted");
    expect(
        sys::tls_set(3) == sys::EINVAL,
        b"misaligned TLS base accepted",
    );
    expect(
        sys::futex_wake(cell(WORD), 0) == sys::EINVAL,
        b"zero-count futex wake accepted",
    );
    expect(
        sys::futex_wait(0xdead_beef as *mut u32, 0, 1) == sys::EFAULT,
        b"bad futex pointer accepted",
    );

    let main_tls = match sys::mmap(TLS_BYTES) {
        Ok(ptr) => ptr,
        Err(_) => die(b"main TLS mapping refused"),
    };
    // SAFETY: main_tls names a fresh 4 KiB writable mapping and u64 is aligned.
    unsafe { (main_tls.as_ptr().cast::<u64>()).write(MAIN_MARK) };
    expect(
        sys::tls_set(main_tls.as_ptr() as u64) == 0 && fs_slot() == MAIN_MARK,
        b"main TLS publication",
    );

    prove_the_guard_below_a_stack();
    let worker_stack = new_stack();
    // SAFETY: the TLS block is the last page of a fresh writable mapping, so it is
    // aligned for u64, and no thread runs on that mapping yet.
    unsafe { worker_stack.tls().cast::<u64>().write(WORKER_MARK) };
    write(STAGE, STAGE_EMPTY);
    write(STOP, 0);
    write(WORD, 0);

    let tid = worker_stack.start(worker, worker_stack.tls() as u64);
    expect(tid > 0, b"thread_create refused valid context");

    // No syscall in this loop: only PIT preemption lets the worker start, then
    // lets main resume while the worker remains in its own syscall-free spin.
    let mut spins = 0u32;
    while read(STAGE) == STAGE_EMPTY && spins < MAX_SPINS {
        core::hint::spin_loop();
        spins = spins.saturating_add(1);
    }
    expect(
        read(STAGE) == STAGE_STARTED,
        b"PIT did not switch both threads",
    );
    expect(fs_slot() == MAIN_MARK, b"main TLS base was not restored");
    write(STOP, 1);

    expect(
        sys::futex_wait(cell(WORD), 0, 1_000_000_000) == 0,
        b"futex handoff did not wake main",
    );
    expect(read(WORD) == FUTEX_VALUE, b"futex handoff value");
    expect(
        read(STAGE) == STAGE_HANDOFF,
        b"worker did not finish handoff",
    );
    expect(
        fs_slot() == MAIN_MARK,
        b"main TLS base changed across futex",
    );

    let mut code = -1i64;
    expect(
        sys::thread_join(tid as u32, &mut code) == 0,
        b"thread_join failed",
    );
    expect(code == WORKER_EXIT, b"wrong worker exit code");
    expect(
        sys::thread_join(tid as u32, &mut code) == sys::EINVAL,
        b"thread joined twice",
    );
    expect(
        sys::thread_join(0, &mut code) == sys::EINVAL,
        b"self join accepted",
    );
    expect(
        sys::thread_join(u32::MAX, &mut code) == sys::EINVAL,
        b"foreign tid accepted",
    );
    expect(worker_stack.release() == 0, b"worker stack unmap");
    prove_an_end_wakes_who_can_go_on();
    sys::write_str("USER_THREAD_OK\n");

    // No runnable sibling remains: the finite path must reach EAGAIN, while
    // the indefinite no-progress case must be refused instead of hanging.
    let started = sys::time();
    expect(
        sys::futex_wait(cell(WORD), FUTEX_VALUE, 20_000_000) == sys::EAGAIN,
        b"futex timeout did not return EAGAIN",
    );
    let elapsed = sys::time().saturating_sub(started);
    expect((20..220).contains(&elapsed), b"futex timeout elapsed bound");
    expect(
        sys::futex_wait(cell(WORD), FUTEX_VALUE, 0) == sys::EINVAL,
        b"indefinite no-progress wait accepted",
    );
    expect(
        sys::futex_wait(cell(WORD), FUTEX_VALUE ^ 1, 0) == 0,
        b"futex value-mismatch fast path",
    );
    expect(
        sys::futex_wake(cell(WORD), u32::MAX) == 0,
        b"empty futex wake count",
    );
    sys::write_str("USER_FUTEX_OK\n");
    prove_two_threads_share_a_table();
}

/// Issue #88: two threads of one program add into the same counter, with no
/// lock, while the tick keeps switching between them. Each adds `TALLY_STEPS`
/// times, so the total is exact only if no increment is lost.
static TALLY: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
const TALLY_STEPS: u32 = 20_000;

extern "C" fn tally_worker(_: u64) -> ! {
    for _ in 0..TALLY_STEPS {
        TALLY.fetch_add(1, core::sync::atomic::Ordering::SeqCst);
    }
    sys::thread_exit(0)
}

fn prove_two_threads_share_a_table() {
    let first = new_stack();
    let second = new_stack();
    let a = first.start(tally_worker, 0);
    let b = second.start(tally_worker, 0);
    expect(a > 0 && b > 0, b"tally thread refused");
    let mut code = -1i64;
    expect(
        sys::thread_join(a as u32, &mut code) == 0 && code == 0,
        b"tally join first",
    );
    expect(
        sys::thread_join(b as u32, &mut code) == 0 && code == 0,
        b"tally join second",
    );
    expect(
        TALLY.load(core::sync::atomic::Ordering::SeqCst) == 2 * TALLY_STEPS,
        b"two threads lost an increment",
    );
    expect(first.release() == 0, b"tally stack unmap");
    expect(second.release() == 0, b"tally stack unmap");
    sys::write_str("USER_THREADS_TALLY_OK\n");
    prove_two_threads_share_a_file();
    sys::write_str("USER_THREADS_FILE_OK\n");
    prove_a_disk_wait_lets_a_sibling_run();
    sys::write_str("USER_THREADS_DISK_OK\n");
    prove_a_disk_wait_forgets_what_it_checked();
    sys::write_str("USER_THREADS_STALE_OK\n");
}

/// Issue #88, disk: a file that is not in memory is loaded from the disk by the
/// first read. While that read waits, a sibling thread keeps counting, so the
/// count must move during the read.
const COLD_PATH: &[u8] = b"/COLD.DAT";
const COLD_BYTES: usize = 16 * 1024;
static SPIN: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static SPIN_STOP: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

extern "C" fn spinner(_: u64) -> ! {
    while !SPIN_STOP.load(core::sync::atomic::Ordering::SeqCst) {
        SPIN.fetch_add(1, core::sync::atomic::Ordering::SeqCst);
    }
    sys::thread_exit(0)
}

/// Write the file and close it, which leaves it on the disk only.
fn make_the_cold_file() {
    let made = sys::fs_open(COLD_PATH, sys::O_RDWR | sys::O_CREAT | sys::O_TRUNC);
    expect(made > 0, b"cold file create");
    let block = [0x5au8; RECORD_BYTES * 16];
    for _ in 0..(COLD_BYTES / block.len()) {
        expect(
            sys::fs_write(made, &block) == block.len() as i64,
            b"cold file write",
        );
    }
    expect(sys::fs_close(made) == 0, b"cold file close");
}

fn prove_a_disk_wait_lets_a_sibling_run() {
    make_the_cold_file();

    let stack = new_stack();
    let tid = stack.start(spinner, 0);
    expect(tid > 0, b"spinner refused");

    let fd = sys::fs_open(COLD_PATH, sys::O_RDONLY);
    expect(fd > 0, b"cold file reopen");
    let before = SPIN.load(core::sync::atomic::Ordering::SeqCst);
    let mut back = [0u8; RECORD_BYTES * 16];
    let mut total = 0usize;
    while total < COLD_BYTES {
        let n = sys::fs_read(fd, &mut back);
        expect(n > 0, b"cold file read");
        total += n as usize;
    }
    let after = SPIN.load(core::sync::atomic::Ordering::SeqCst);
    expect(
        after > before,
        b"the sibling did not run during the disk read",
    );
    expect(sys::fs_close(fd) == 0, b"cold file close after read");

    SPIN_STOP.store(true, core::sync::atomic::Ordering::SeqCst);
    let mut code = -1i64;
    expect(
        sys::thread_join(tid as u32, &mut code) == 0 && code == 0,
        b"spinner join",
    );
    expect(stack.release() == 0, b"spinner stack unmap");
    expect(sys::fs_unlink(COLD_PATH) == 0, b"cold file unlink");
}

/// Issue #78, S4: while a call waits for the disk, a sibling takes away what the call
/// is about, the buffer or the descriptor. The call must look at both after the wait:
/// it ends with an error, and the kernel neither writes to memory that is gone nor
/// changes the file.
///
/// `STALE_GO` is set right before the call, and the sibling gives its turn away until
/// then, so it acts at the first pause of the load. A tick in between could only make
/// it act before the call, with the same answers.
static STALE_GO: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static STALE_READY: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
const STALE_BUFFER: usize = 4096;
/// Turns that the sibling gives away before it says that nobody called it.
const STALE_TURNS: u32 = 1_000_000;

fn wait_for_the_call() {
    use core::sync::atomic::Ordering::SeqCst;
    STALE_READY.store(true, SeqCst);
    let mut turns = 0u32;
    while !STALE_GO.load(SeqCst) {
        if turns == STALE_TURNS {
            sys::thread_exit(93);
        }
        turns += 1;
        sys::yield_now();
    }
}

extern "C" fn unmaps_the_buffer(address: u64) -> ! {
    wait_for_the_call();
    let Some(buffer) = core::ptr::NonNull::new(address as *mut u8) else {
        sys::thread_exit(94)
    };
    sys::thread_exit(sys::munmap(buffer, STALE_BUFFER))
}

extern "C" fn closes_the_file(fd: u64) -> ! {
    wait_for_the_call();
    sys::thread_exit(sys::fs_close(fd as i64))
}

/// The answer of `call`, during which a sibling runs `entry`. That must succeed.
fn beside(entry: extern "C" fn(u64) -> !, arg: u64, call: impl FnOnce() -> i64) -> i64 {
    use core::sync::atomic::Ordering::SeqCst;
    STALE_GO.store(false, SeqCst);
    STALE_READY.store(false, SeqCst);
    let stack = new_stack();
    let tid = stack.start(entry, arg);
    expect(tid > 0, b"stale thread refused");
    while !STALE_READY.load(SeqCst) {
        sys::yield_now();
    }
    STALE_GO.store(true, SeqCst);
    let answer = call();
    let mut code = -1i64;
    expect(
        sys::thread_join(tid as u32, &mut code) == 0 && code == 0,
        b"the sibling could not take it away",
    );
    expect(stack.release() == 0, b"stale stack unmap");
    answer
}

/// `fs_read` or `fs_write` of memory that a sibling unmaps during the call. A slice of
/// `userlib` would promise that the memory stays.
fn transfer(nr: u64, fd: i64, buffer: core::ptr::NonNull<u8>) -> i64 {
    let answer: i64;
    // SAFETY: `int 0x80` enters the kernel through its DPL3 gate. `nr` is `NR_FS_READ`
    // or `NR_FS_WRITE`, whose arguments are these three. The kernel checks the address
    // when it uses it, no reference to that memory exists here, and nothing but the
    // kernel and the sibling's `munmap` uses it.
    unsafe {
        core::arch::asm!(
            "int 0x80",
            inlateout("rax") nr as i64 => answer,
            in("rdi") fd,
            in("rsi") buffer.as_ptr(),
            in("rdx") STALE_BUFFER,
            lateout("rcx") _,
            lateout("r11") _,
            options(nostack),
        );
    }
    answer
}

fn open_the_cold_file(flags: u64) -> i64 {
    let fd = sys::fs_open(COLD_PATH, flags);
    expect(fd > 0, b"stale file open");
    fd
}

fn stale_buffer() -> core::ptr::NonNull<u8> {
    match sys::mmap(STALE_BUFFER) {
        Ok(buffer) => buffer,
        Err(_) => die(b"stale buffer refused"),
    }
}

fn prove_a_disk_wait_forgets_what_it_checked() {
    make_the_cold_file();

    let fd = open_the_cold_file(sys::O_RDONLY);
    let buffer = stale_buffer();
    let answer = beside(unmaps_the_buffer, buffer.as_ptr() as u64, || {
        transfer(sys::NR_FS_READ, fd, buffer)
    });
    expect(answer == sys::EFAULT, b"read into an unmapped buffer");
    expect(sys::fs_close(fd) == 0, b"stale read close");

    let fd = open_the_cold_file(sys::O_RDWR);
    let buffer = stale_buffer();
    let answer = beside(unmaps_the_buffer, buffer.as_ptr() as u64, || {
        transfer(sys::NR_FS_WRITE, fd, buffer)
    });
    expect(answer == sys::EFAULT, b"write from an unmapped buffer");
    expect(sys::fs_close(fd) == 0, b"stale write close");

    let fd = open_the_cold_file(sys::O_RDONLY);
    let mut back = [0u8; RECORD_BYTES * 16];
    let mut total = 0usize;
    loop {
        let n = sys::fs_read(fd, &mut back);
        expect(n >= 0, b"stale file read");
        if n == 0 {
            break;
        }
        expect(
            back[..n as usize].iter().all(|byte| *byte == 0x5a),
            b"a refused write changed the file",
        );
        total += n as usize;
    }
    expect(total == COLD_BYTES, b"a refused write changed the length");
    expect(sys::fs_close(fd) == 0, b"stale check close");

    let fd = open_the_cold_file(sys::O_RDONLY);
    let answer = beside(closes_the_file, fd as u64, || sys::fs_read(fd, &mut back));
    expect(answer == sys::EINVAL, b"read of a closed file");
    expect(
        sys::fs_close(fd) == sys::EINVAL,
        b"the stale file closed twice",
    );
    expect(sys::fs_unlink(COLD_PATH) == 0, b"stale file unlink");
}

/// Issue #88, files: two threads of one program write their own records into
/// one file, each with its own descriptor, at different offsets. Every record
/// must come back exactly, so neither thread's writes land in the other's part.
const FILE_PATH: &[u8] = b"/TALLY.DAT";
const RECORDS: u64 = 16;
const RECORD_BYTES: usize = 256;
const REGION_BYTES: u64 = 4096;

extern "C" fn file_worker(region: u64) -> ! {
    let fill = (region as u8).wrapping_add(1);
    let fd = sys::fs_open(FILE_PATH, sys::O_RDWR);
    if fd <= 0 {
        sys::thread_exit(93);
    }
    let record = [fill; RECORD_BYTES];
    for index in 0..RECORDS {
        let at = region * REGION_BYTES + index * RECORD_BYTES as u64;
        if sys::fs_seek(fd, at as i64, sys::SEEK_SET) != at as i64
            || sys::fs_write(fd, &record) != RECORD_BYTES as i64
        {
            sys::thread_exit(94);
        }
    }
    sys::thread_exit(if sys::fs_close(fd) == 0 { 0 } else { 95 })
}

fn prove_two_threads_share_a_file() {
    let made = sys::fs_open(FILE_PATH, sys::O_RDWR | sys::O_CREAT | sys::O_TRUNC);
    expect(made > 0, b"tally file create");
    expect(sys::fs_close(made) == 0, b"tally file close");

    let first = new_stack();
    let second = new_stack();
    let a = first.start(file_worker, 0);
    let b = second.start(file_worker, 1);
    expect(a > 0 && b > 0, b"file thread refused");
    let mut code = -1i64;
    expect(
        sys::thread_join(a as u32, &mut code) == 0 && code == 0,
        b"file join first",
    );
    expect(
        sys::thread_join(b as u32, &mut code) == 0 && code == 0,
        b"file join second",
    );
    expect(first.release() == 0, b"file stack unmap");
    expect(second.release() == 0, b"file stack unmap");

    let fd = sys::fs_open(FILE_PATH, sys::O_RDONLY);
    expect(fd > 0, b"tally file reopen");
    let mut back = [0u8; RECORD_BYTES];
    for region in 0..2u64 {
        let fill = (region as u8).wrapping_add(1);
        for index in 0..RECORDS {
            let at = region * REGION_BYTES + index * RECORD_BYTES as u64;
            expect(
                sys::fs_seek(fd, at as i64, sys::SEEK_SET) == at as i64
                    && sys::fs_read(fd, &mut back) == RECORD_BYTES as i64,
                b"tally record read",
            );
            expect(
                back.iter().all(|b| *b == fill),
                b"record bytes from the other thread",
            );
        }
    }
    expect(sys::fs_close(fd) == 0, b"tally file close after read");
    expect(sys::fs_unlink(FILE_PATH) == 0, b"tally file unlink");
}
