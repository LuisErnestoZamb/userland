//! Threads that wait in the kernel while others of their program go on
//! (issue #66).

use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use user_app::Text;
use userlib as sys;

const STACK: usize = 4 * 4096;
const PAGE: usize = 4096;
/// How long one sleeps in one `clock_sleep`.
const SLEEP_NS: i64 = 6_000_000_000;
/// QEMU has no machine with this address, so connecting takes the kernel all the
/// time it allows.
const NOBODY: [u8; 4] = [10, 0, 2, 77];

/// The word that nobody ever changes nor wakes.
static NEVER: AtomicU32 = AtomicU32::new(0);

/// Ends [`computes`].
pub static STOP: AtomicBool = AtomicBool::new(false);

/// Compute until somebody ends it, and say how it advances: a line for each
/// piece of the same work, with the number it was given.
pub extern "C" fn computes(me: u64) -> ! {
    while !STOP.load(Ordering::Relaxed) {
        for _ in 0..200 {
            super::work(100_000);
        }
        say(format_args!("testapp: computes {me}\n"));
    }
    sys::thread_exit(14)
}

/// A thread and its memory: a page for TLS, and the stack.
pub struct Worker {
    tid: u32,
    memory: core::ptr::NonNull<u8>,
}

impl Worker {
    pub fn start(entry: extern "C" fn(u64) -> !) -> Result<Self, i64> {
        let memory = sys::mmap(PAGE + STACK)?;
        let base = memory.as_ptr() as u64;
        let top = base + (PAGE + STACK) as u64;
        // 8 past a multiple of 16 is what a function expects at its entry; the
        // kernel wants a multiple, and these entries never return.
        match sys::thread_create(entry as *const () as u64, 0, top, base) {
            tid @ 1.. => Ok(Worker {
                tid: tid as u32,
                memory,
            }),
            errno => {
                let _ = sys::munmap(memory, PAGE + STACK);
                Err(errno)
            }
        }
    }

    /// Wait for its end. Its exit code, or an errno.
    pub fn join(self) -> i64 {
        let mut code = 0;
        let joined = sys::thread_join(self.tid, &mut code);
        let _ = sys::munmap(self.memory, PAGE + STACK);
        if joined < 0 { joined } else { code }
    }
}

/// What [`takes_memory`] asks for first.
const MEMORY: usize = 1 << 20;

/// More memory than any program had before reemplazo's issue #90, and then all
/// that is free for programs. The end of the program gives everything back.
pub extern "C" fn takes_memory(_: u64) -> ! {
    take_memory();
    sys::thread_exit(15)
}

fn take_memory() {
    let first = match sys::mmap(MEMORY) {
        Ok(first) => first,
        Err(errno) => return say(format_args!("testapp: no memory errno={errno}\n")),
    };
    // SAFETY: the kernel has just mapped these `MEMORY` zeroed bytes, aligned to
    // a page, for this process; nothing else has their address and nothing
    // unmaps them.
    let words = unsafe {
        core::slice::from_raw_parts_mut(first.as_ptr().cast::<u64>(), MEMORY / size_of::<u64>())
    };
    let clean = words.iter().all(|word| *word == 0);
    for (index, word) in words.iter_mut().enumerate() {
        *word = !(index as u64);
    }
    // Volatile, so that what is compared comes from the memory.
    let kept = words.iter().enumerate().all(|(index, word)| {
        // SAFETY: `word` is a reference to one of those.
        let read = unsafe { core::ptr::from_ref(word).read_volatile() };
        read == !(index as u64)
    });
    let state = if clean && kept { "whole" } else { "differs" };

    // Twice as much while there is, then half: the last page too, and few
    // mappings.
    let (mut size, mut total, mut errno) = (MEMORY, MEMORY, 0);
    let mut grows = true;
    while size >= PAGE {
        match sys::mmap(size) {
            Ok(_) => {
                total += size;
                if grows {
                    size *= 2;
                    continue;
                }
            }
            Err(refused) => {
                errno = refused;
                grows = false;
            }
        }
        size /= 2;
    }
    let (first, total) = (MEMORY / 1024, total / 1024);
    say(format_args!(
        "testapp: memory {first} KiB {state}, {total} KiB in all errno={errno}\n"
    ));
}

fn say(line: core::fmt::Arguments<'_>) {
    sys::write_str(Text::<97>::of(line).as_str());
}

pub extern "C" fn sleeps(_: u64) -> ! {
    let deadline = sys::clock_monotonic_ns().saturating_add(SLEEP_NS);
    let result = sys::clock_sleep_until(deadline);
    say(format_args!("testapp: thread slept errno={result}\n"));
    sys::thread_exit(11)
}

pub extern "C" fn connects(_: u64) -> ! {
    let result = sys::sock_connect(&NOBODY, 80);
    say(format_args!("testapp: thread connect errno={result}\n"));
    sys::thread_exit(12)
}

extern "C" fn waits(_: u64) -> ! {
    let _ = sys::futex_wait(NEVER.as_ptr(), 0, 0);
    sys::thread_exit(13)
}

/// A process that ends only when somebody ends it: one thread sleeps, one waits
/// for the network, one for a futex, and the first one for that one.
pub fn wait_for_the_end() -> ! {
    let [_, _, last] = [sleeps, connects, waits].map(Worker::start);
    let result = last.map_or_else(|errno| errno, Worker::join);
    say(format_args!("testapp: nobody ended it, {result}\n"));
    sys::exit(1)
}
