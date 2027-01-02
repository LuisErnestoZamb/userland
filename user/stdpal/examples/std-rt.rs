//! An ordinary `std` program (reemplazo issue #78, S3): it has a `fn main` and no
//! `#![no_main]`, so it starts at `std`'s own entry (patch `0017`) and goes
//! through `lang_start`, and what `main` returns is the exit status.
//!
//! `std-smoke` starts it once per case, with the case after its name, and
//! compares the exit status. This program also checks what `lang_start` set up:
//! the main thread has its name. A failed check prints `STD_SMOKE_FAIL`, which
//! fails the lane.
#![feature(restricted_std)]

use std::io::{ErrorKind, Read as _, Write as _};
use std::process::{ExitCode, exit};
use std::thread;
use std::time::Duration;

/// Longer than `std-smoke` waits, so a process that waits for it fails.
const LONG: Duration = Duration::from_secs(60);

/// The case `arguments`, with those that `std-smoke` gives it (`RT_ARGUMENTS`).
const ARGUMENTS: [&str; 4] = ["/CHILD.ELF", "arguments", "", "forty two"];

/// How many lines the cases `print` and `both` give, the same as `PRINTED_LINES`
/// in `std-smoke`: more than twice what the largest pipe holds.
const PRINTED_LINES: usize = 9000;

/// How many short arguments the case `many` has, and the bytes that all of them
/// take with their NULs, the same as `MANY` and `ARGV_CAP` in `std-smoke`.
const MANY: usize = 500;
const ARGV_CAP: usize = u16::MAX as usize - 8 - 2 * (MANY + 3);

/// The buffer of the case `long`, more than one call to the kernel reads.
const LONG_BUFFER: usize = 100 * 1024;

/// Whether the input is `LONG_BYTES` of `std-smoke`, in order. Each read has room for
/// more than the kernel takes in one call.
fn has_long_input() -> std::io::Result<bool> {
    let mut input = std::io::stdin().lock();
    let mut buffer = vec![0_u8; LONG_BUFFER];
    let mut total = 0;
    loop {
        let count = input.read(&mut buffer)?;
        if count == 0 {
            return Ok(total == LONG_BYTES);
        }
        let expected = (total..).map(|index| (index % 251) as u8);
        if !buffer[..count].iter().copied().eq(expected.take(count)) {
            return Ok(false);
        }
        total += count;
    }
}

/// How many bytes `std-smoke` gives the case `long`, the same number as there.
const LONG_BYTES: usize = 200_000;

/// Whether this process began as the kernel starts one: no variables, and in `/`.
fn has_empty_surroundings() -> bool {
    std::env::vars_os().next().is_none()
        && matches!(std::env::current_dir(), Ok(directory) if directory.as_os_str() == "/")
}

/// The program, the case, the short arguments, and one that takes the rest.
fn has_many_arguments() -> bool {
    let arguments: Vec<String> = std::env::args().collect();
    let bytes: usize = arguments.iter().map(|one| one.len() + 1).sum();
    arguments.len() == MANY + 3
        && bytes == ARGV_CAP
        && (0..MANY).all(|number| arguments[number + 2] == format!("argument {number}"))
        && arguments[MANY + 2].bytes().all(|byte| byte == b'x')
}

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
    match std::env::args().nth(1).as_deref() {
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
        // The kernel gets the last byte only: a negative status is an errno there.
        Some("negative") => exit(-1),
        Some("sleep") => {
            thread::sleep(LONG);
            Ok(ExitCode::from(13))
        }
        Some("arguments") if std::env::args().eq(ARGUMENTS) => Ok(ExitCode::from(14)),
        Some("many") if has_many_arguments() => Ok(ExitCode::from(16)),
        // Without a line end it stays in stdout's buffer until the runtime cleans
        // up after `main`. The lane waits for it.
        Some("flush") => {
            print!("STD_RT_OK flushed after main");
            Ok(ExitCode::from(12))
        }
        // Its stdout is a pipe here, and nobody reads it at first. `println!`
        // panics if it cannot write.
        Some("print") => {
            for line in 0..PRINTED_LINES {
                println!("printed line {line}");
            }
            Ok(ExitCode::SUCCESS)
        }
        // First all of one stream and then all of the other, so whoever reads them
        // one after the other never sees the end.
        Some("both") => {
            for line in 0..PRINTED_LINES {
                eprintln!("error line {line}");
            }
            for line in 0..PRINTED_LINES {
                println!("printed line {line}");
            }
            Ok(ExitCode::SUCCESS)
        }
        // Its input to its output, until the input ends.
        Some("copy") => {
            let mut input = String::new();
            std::io::stdin()
                .read_to_string(&mut input)
                .map_err(|e| format!("copy: {e}"))?;
            print!("{input}");
            Ok(ExitCode::from(15))
        }
        Some("long") if has_long_input().map_err(|e| format!("long: {e}"))? => {
            Ok(ExitCode::from(18))
        }
        Some("surroundings") if has_empty_surroundings() => Ok(ExitCode::from(19)),
        // Its stdout is a file that `std-smoke` has open too.
        Some("shared") => {
            print!("through a shared file");
            Ok(ExitCode::from(17))
        }
        // Its stdout is a file that can hold no more. `println!` does not return its
        // error, it panics with it, so the kind comes from `writeln!`.
        Some("full") => {
            let result = writeln!(std::io::stdout(), "no room for this");
            if !matches!(&result, Err(e) if e.kind() == ErrorKind::StorageFull) {
                return Err(format!("full: {result:?}"));
            }
            println!("no room for this");
            Ok(ExitCode::SUCCESS)
        }
        case => {
            println!("STD_SMOKE_FAIL: rt case {case:?}");
            Ok(ExitCode::FAILURE)
        }
    }
}
