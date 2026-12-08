//! Mount of the thread-local key backend inside the clock harness's `sys`
//! module — the thread backend's trampoline names
//! `crate::sys::thread_local::key::run_dtors`.

pub mod key;
