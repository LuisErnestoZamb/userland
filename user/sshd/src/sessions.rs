//! The threads of the service, one for each connection.
//!
//! There is no heap and no fixed number of them: what the service keeps about a
//! session is in the TLS page of the session's own thread, where nothing else
//! is, and those pages are a list.

use core::ptr::{self, addr_of, addr_of_mut};
use core::sync::atomic::{AtomicBool, Ordering};

use userlib::{self as sys, ThreadStack};

use crate::{Keys, serve};

/// Stack of one session. The frames of the release build add up to some 25 KiB: the
/// packets, the output of a command, and the check of a signature.
const STACK: usize = 64 * 1024;

/// What the thread of a session uses. It never changes but for the two flags.
struct Shared {
    conn: i64,
    keys: *const Keys,
    authenticated: AtomicBool,
    /// The thread uses nothing of its page any more, and is about to end.
    done: AtomicBool,
}

struct Session {
    shared: Shared,
    /// The rest is for the thread of [`Sessions`] alone.
    tid: u32,
    stack: ThreadStack,
    next: *mut Session,
}

const _: () = assert!(size_of::<Session>() <= ThreadStack::TLS_BYTES);
const _: () = assert!(align_of::<Session>() <= 4096);

/// The sessions that run, and those that ended and were not reaped.
pub struct Sessions {
    keys: *const Keys,
    first: *mut Session,
}

impl Sessions {
    /// # Safety
    /// `keys` can be read, and nobody writes to it, until the process ends.
    pub unsafe fn new(keys: *const Keys) -> Self {
        Self {
            keys,
            first: ptr::null_mut(),
        }
    }

    /// Serve `conn` in a thread of its own, which closes it. `false`: there is no
    /// memory for one, and `conn` is as it was.
    pub fn start(&mut self, conn: i64) -> bool {
        let Ok(stack) = ThreadStack::new(STACK) else {
            return false;
        };
        let session = stack.tls().cast::<Session>();
        // SAFETY: `session` is the TLS page of a new mapping: writable, aligned to
        // a page, long enough (asserted above), and no thread has it yet.
        unsafe {
            session.write(Session {
                shared: Shared {
                    conn,
                    keys: self.keys,
                    authenticated: AtomicBool::new(false),
                    done: AtomicBool::new(false),
                },
                tid: 0,
                stack,
                next: self.first,
            });
        }
        // SAFETY: written just now. The thread gets a pointer to `shared` alone, so
        // the references to the other fields, here and below, are the only ones.
        let tid = unsafe {
            let shared = addr_of!((*session).shared);
            (*session).stack.start(run, shared as u64)
        };
        let Ok(tid @ 1..) = u32::try_from(tid) else {
            // SAFETY: no thread was made, so this is the only user of the page. The
            // stack is moved out of it before the page goes.
            unsafe { addr_of!((*session).stack).read() }.release();
            return false;
        };
        // SAFETY: as above; the thread does not use this field.
        unsafe { addr_of_mut!((*session).tid).write(tid) };
        self.first = session;
        true
    }

    /// How many clients have not signed in.
    pub fn strangers(&self) -> usize {
        let mut count = 0;
        let mut at = self.first;
        while !at.is_null() {
            // SAFETY: a session in the list keeps its page until `reap` takes it
            // out. `shared` is only read, or changed through its atomics.
            let (shared, next) = unsafe { (&(*at).shared, (*at).next) };
            let signed_in = shared.authenticated.load(Ordering::Acquire);
            count += usize::from(!signed_in && !shared.done.load(Ordering::Acquire));
            at = next;
        }
        count
    }

    /// Give back the memory of the sessions that ended.
    pub fn reap(&mut self) {
        let mut link: *mut *mut Session = &mut self.first;
        loop {
            // SAFETY: `link` is `self.first` or the `next` of a session that is in
            // the list, and only this thread uses those.
            let at = unsafe { *link };
            if at.is_null() {
                return;
            }
            // SAFETY: as in `strangers`.
            if !unsafe { &(*at).shared }.done.load(Ordering::Acquire) {
                // SAFETY: as above; the session stays in the list.
                link = unsafe { addr_of_mut!((*at).next) };
                continue;
            }
            let mut code = 0;
            // SAFETY: only this thread uses `tid`. The join waits no longer than
            // the few instructions between `done` and the end of the thread.
            if sys::thread_join(unsafe { (*at).tid }, &mut code) != 0 {
                // It cannot be known whether the thread is off its stack.
                sys::write(1, b"FATAL: sshd: a session cannot be joined\n");
                sys::exit(9);
            }
            // SAFETY: the thread is gone, so nobody else uses the page. `next` and
            // the stack are moved out of it before it goes.
            unsafe {
                *link = (*at).next;
                addr_of!((*at).stack).read().release();
            }
        }
    }
}

/// The thread of one session.
extern "C" fn run(shared: u64) -> ! {
    // SAFETY: `start` passes the address of the `Shared` in this thread's own TLS
    // page, which stays until `reap` has joined this thread.
    let shared = unsafe { &*(shared as *const Shared) };
    // SAFETY: the contract of `Sessions::new`.
    let keys = unsafe { &*shared.keys };
    serve(shared.conn, keys, || {
        shared.authenticated.store(true, Ordering::Release);
    });
    shared.done.store(true, Ordering::Release);
    sys::thread_exit(0)
}
