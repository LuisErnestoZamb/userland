//! An ordinary `std` program (reemplazo issue #78, S3): it has a `fn main` and no
//! `#![no_main]`, so it starts at `std`'s own entry (patch `0017`) and goes
//! through `lang_start`, and what `main` returns is the exit status.
//!
//! `std-smoke` starts it once per case, with the case as its only argument, and
//! compares the exit status. This program also checks what `lang_start` set up:
//! the main thread has its name. A failed check prints `STD_SMOKE_FAIL`, which
//! fails the lane.
#![feature(restricted_std)]

use std::process::{ExitCode, exit};
use std::thread;
use std::time::Duration;

/// Longer than `std-smoke` waits, so a process that waits for it fails.
const LONG: Duration = Duration::from_secs(60);

/// Start a thread that is asleep for longer than the process lives.
fn sleeper() {
    thread::spawn(|| thread::sleep(LONG));
    // Let it get as far as its sleep.
    thread::sleep(Duration::from_millis(50));
}

fn main() -> Result<ExitCode, String> {
    if thread::current().name() != Some("main") {
        println!("STD_SMOKE_FAIL: rt main thread has no name");
        exit(1);
    }
    match std::env::args().next().as_deref() {
        Some("ok") => Ok(ExitCode::SUCCESS),
        Some("code") => Ok(ExitCode::from(9)),
        Some("error") => Err("expected: main returned an error".into()),
        Some("panic") => panic!("expected: main panicked"),
        Some("return-beside-a-sleeper") => {
            sleeper();
            Ok(ExitCode::from(10))
        }
        Some("exit-beside-a-sleeper") => {
            sleeper();
            exit(11)
        }
        // Without a line end it stays in stdout's buffer until the runtime cleans
        // up after `main`. The lane waits for it.
        Some("flush") => {
            print!("STD_RT_OK flushed after main");
            Ok(ExitCode::from(12))
        }
        case => {
            println!("STD_SMOKE_FAIL: rt case {case:?}");
            Ok(ExitCode::FAILURE)
        }
    }
}
