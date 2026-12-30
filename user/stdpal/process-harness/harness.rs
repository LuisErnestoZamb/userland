//! Host proof for the exact generated process backend (patch `0018`) over a fake
//! kernel that models `spawn_path`, `waitpid` and `kill` as
//! `kernel/src/userland/spawn.rs` has them.

#![feature(
    exact_size_is_empty,
    io_error_input_output_error,
    io_error_uncategorized
)]
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io::ErrorKind;
use std::sync::{Mutex, MutexGuard};

pub use std::{ffi, fmt, num, path, slice, time};

/// std's `io`, plus the crate-internal `const_error!` the backends use.
pub mod io {
    pub use std::io::{Error, ErrorKind, Result, Stderr, Stdout};

    macro_rules! const_error {
        ($kind:expr, $message:expr $(,)?) => {
            std::io::Error::new($kind, $message)
        };
    }
    pub(crate) use const_error;
}

pub mod process {
    use crate::sys::pipe::Pipe;

    pub struct StdioPipes {
        pub stdin: Option<Pipe>,
        pub stdout: Option<Pipe>,
        pub stderr: Option<Pipe>,
    }
}

/// `wait` sleeps here: it takes no time, and the children run meanwhile.
pub mod thread {
    pub fn sleep(pause: std::time::Duration) {
        crate::kernel(|k| {
            k.sleeps.push(pause);
            for child in k.children.values_mut() {
                child.left = child.left.saturating_sub(1);
            }
        });
    }
}

mod sys;
use sys::error::decode_error_kind;
use sys::process::reemplazo::{Command, ExitStatus, Process, Stdio, output};

const EINVAL: i64 = -1;
const EPERM: i64 = -13;
const EBUSY: i64 = -16;

struct Child {
    /// How many sleeps it still runs.
    left: u32,
    code: i64,
}

#[derive(Default)]
struct Kernel {
    children: BTreeMap<u32, Child>,
    /// What the next spawn gives; `EINVAL` without one.
    next: Option<Result<Child, i64>>,
    spawned: Vec<(Vec<u8>, Vec<u8>)>,
    waits: usize,
    kills: usize,
    /// `kill` answers this and does nothing.
    kill_refusal: Option<i64>,
    sleeps: Vec<std::time::Duration>,
}

static KERNEL: Mutex<Option<Kernel>> = Mutex::new(None);
static SERIAL: Mutex<()> = Mutex::new(());

fn kernel<T>(f: impl FnOnce(&mut Kernel) -> T) -> T {
    let mut kernel = KERNEL.lock().unwrap_or_else(|poison| poison.into_inner());
    f(kernel.get_or_insert_with(Kernel::default))
}

fn fresh() -> MutexGuard<'static, ()> {
    let guard = SERIAL.lock().unwrap_or_else(|poison| poison.into_inner());
    kernel(|k| *k = Kernel::default());
    guard
}

const PID: u32 = 0x0003_0007;

#[unsafe(no_mangle)]
extern "C" fn reemplazo_harness_syscall(nr: u64, a1: u64, a2: u64, a3: u64, a4: u64) -> i64 {
    // SAFETY: the pointers come from live buffers of the backend under test, with
    // the lengths it passed.
    let bytes = |at: u64, len: u64| unsafe {
        std::slice::from_raw_parts(at as *const u8, len as usize).to_vec()
    };
    kernel(|k| match nr {
        61 => {
            k.spawned.push((bytes(a1, a2), bytes(a3, a4)));
            match k.next.take().unwrap_or(Err(EINVAL)) {
                Ok(child) => {
                    k.children.insert(PID, child);
                    i64::from(PID)
                }
                Err(errno) => errno,
            }
        }
        23 => {
            k.waits += 1;
            assert_eq!(a2, 0, "WNOHANG makes a child that runs look like success");
            let pid = a1 as u32;
            match k.children.get(&pid) {
                None => EINVAL,
                Some(child) if child.left > 0 => EBUSY,
                Some(_) => k.children.remove(&pid).unwrap().code,
            }
        }
        24 => {
            k.kills += 1;
            if let Some(errno) = k.kill_refusal {
                return errno;
            }
            match k.children.get_mut(&(a1 as u32)) {
                // It ends a little later, with the status 0.
                Some(child) if child.left > 0 => {
                    *child = Child { left: 1, code: 0 };
                    0
                }
                _ => EPERM,
            }
        }
        _ => panic!("system call {nr}"),
    })
}

fn command(args: &[&str]) -> Command {
    let mut command = Command::new(OsStr::new("/APPS/CHILD.ELF"));
    for arg in args {
        command.arg(OsStr::new(arg));
    }
    command
}

/// Start a child that runs for `left` sleeps and ends with `code`.
fn child(left: u32, code: i64) -> Process {
    kernel(|k| k.next = Some(Ok(Child { left, code })));
    let (process, pipes) = command(&[]).spawn(Stdio::Inherit, true).unwrap();
    assert!(pipes.stdin.is_none() && pipes.stdout.is_none() && pipes.stderr.is_none());
    assert_eq!(process.id(), PID);
    process
}

/// The kind of the error of a spawn that must not reach the kernel.
fn refused(mut command: Command, default: Stdio) -> ErrorKind {
    let error = command.spawn(default, true).err().expect("it was started");
    assert!(kernel(|k| k.spawned.is_empty()), "the kernel was asked");
    error.kind()
}

#[test]
fn spawn_passes_the_path_and_the_arguments() {
    let _guard = fresh();
    kernel(|k| k.next = Some(Ok(Child { left: 0, code: 0 })));
    command(&["one", "", "a b"])
        .spawn(Stdio::Inherit, true)
        .unwrap();
    let (path, argv) = kernel(|k| k.spawned.remove(0));
    assert_eq!(path, b"/APPS/CHILD.ELF");
    assert_eq!(argv, b"/APPS/CHILD.ELF\0one\0\0a b\0");
}

#[test]
fn a_fifth_argument_is_refused() {
    let _guard = fresh();
    let kind = refused(command(&["1", "2", "3", "4"]), Stdio::Inherit);
    assert_eq!(kind, ErrorKind::ArgumentListTooLong);
}

#[test]
fn more_than_160_bytes_are_refused() {
    let _guard = fresh();
    // The name of the program takes 16 with its NUL, and the argument has one too.
    let kind = refused(command(&["x".repeat(144).as_str()]), Stdio::Inherit);
    assert_eq!(kind, ErrorKind::ArgumentListTooLong);

    kernel(|k| k.next = Some(Ok(Child { left: 0, code: 0 })));
    command(&["x".repeat(143).as_str()])
        .spawn(Stdio::Inherit, true)
        .unwrap();
    assert_eq!(kernel(|k| k.spawned[0].1.len()), 160);
}

#[test]
fn a_nul_in_an_argument_is_refused() {
    let _guard = fresh();
    assert_eq!(
        refused(command(&["a\0b"]), Stdio::Inherit),
        ErrorKind::InvalidInput
    );
}

#[test]
fn environment_and_directory_are_unsupported() {
    let _guard = fresh();
    let mut with_variable = command(&[]);
    with_variable
        .env_mut()
        .set(OsStr::new("KEY"), OsStr::new("value"));
    assert_eq!(
        refused(with_variable, Stdio::Inherit),
        ErrorKind::Unsupported
    );
    let mut without_any = command(&[]);
    without_any.env_mut().clear();
    assert_eq!(refused(without_any, Stdio::Inherit), ErrorKind::Unsupported);
    let mut elsewhere = command(&[]);
    elsewhere.cwd(OsStr::new("/"));
    assert_eq!(refused(elsewhere, Stdio::Inherit), ErrorKind::Unsupported);
}

#[test]
fn only_inherited_streams_are_supported() {
    let _guard = fresh();
    let set: [fn(&mut Command, Stdio); 3] = [Command::stdin, Command::stdout, Command::stderr];
    for set in set {
        for stream in [
            Stdio::Null,
            Stdio::MakePipe,
            Stdio::ParentStdout,
            Stdio::ParentStderr,
        ] {
            let mut command = command(&[]);
            set(&mut command, stream);
            assert_eq!(refused(command, Stdio::Inherit), ErrorKind::Unsupported);
        }
    }
    assert_eq!(
        refused(command(&[]), Stdio::MakePipe),
        ErrorKind::Unsupported
    );
    let error = output(&mut command(&[])).err().unwrap();
    assert_eq!(error.kind(), ErrorKind::Unsupported);

    // What the program asked for goes before the default.
    kernel(|k| k.next = Some(Ok(Child { left: 0, code: 0 })));
    let mut inherits = command(&[]);
    for set in set {
        set(&mut inherits, Stdio::Inherit);
    }
    assert!(inherits.spawn(Stdio::MakePipe, true).is_ok());
}

#[test]
fn a_refused_spawn_keeps_the_errno() {
    let _guard = fresh();
    for (errno, kind) in [
        (-14, ErrorKind::NotFound),
        (-13, ErrorKind::PermissionDenied),
        (-12, ErrorKind::OutOfMemory),
        (-11, ErrorKind::WouldBlock),
        (-7, ErrorKind::ArgumentListTooLong),
        (-8, ErrorKind::Uncategorized),
    ] {
        kernel(|k| k.next = Some(Err(errno)));
        let error = command(&[]).spawn(Stdio::Inherit, true).err().unwrap();
        let raw = error.raw_os_error().unwrap();
        assert_eq!((i64::from(raw), decode_error_kind(raw)), (errno, kind));
    }
}

#[test]
fn wait_asks_until_the_end_and_never_again() {
    let _guard = fresh();
    let mut process = child(8, 7);
    assert_eq!(process.wait().unwrap(), ExitStatus::Exited(7));
    assert_eq!(kernel(|k| k.waits), 9);
    // The pause grows, and stops growing.
    let sleeps = kernel(|k| k.sleeps.iter().map(|s| s.as_millis()).collect::<Vec<_>>());
    assert_eq!(sleeps, [1, 2, 4, 8, 16, 16, 16, 16]);
    // The pid may be another process's now.
    assert_eq!(process.wait().unwrap(), ExitStatus::Exited(7));
    assert_eq!(process.try_wait().unwrap(), Some(ExitStatus::Exited(7)));
    assert!(process.kill().is_ok());
    assert_eq!(kernel(|k| (k.waits, k.kills)), (9, 0));
}

#[test]
fn try_wait_does_not_wait() {
    let _guard = fresh();
    let mut process = child(1, 0);
    assert_eq!(process.try_wait().unwrap(), None);
    assert!(kernel(|k| k.sleeps.is_empty()));
    thread::sleep(std::time::Duration::ZERO);
    assert_eq!(process.try_wait().unwrap(), Some(ExitStatus::default()));
}

#[test]
fn only_status_zero_is_success() {
    let _guard = fresh();
    let zero = child(0, 0).wait().unwrap();
    assert!(zero.exit_ok().is_ok());
    assert_eq!(
        (zero.code(), zero.to_string().as_str()),
        (Some(0), "exit status: 0")
    );
    for code in [1, 101, 255] {
        let status = child(0, code).wait().unwrap();
        assert_eq!(status.code(), Some(code as i32));
        let error = status.exit_ok().unwrap_err();
        assert_eq!(error.code().map(|code| i64::from(code.get())), Some(code));
        let back: ExitStatus = error.into();
        assert_eq!(back, status);
    }
}

#[test]
fn a_killed_child_did_not_succeed() {
    let _guard = fresh();
    let mut process = child(100, 0);
    process.kill().unwrap();
    assert_eq!(process.try_wait().unwrap(), None, "it ends a little later");
    process.kill().unwrap();
    let status = process.wait().unwrap();
    assert_eq!((status, status.code()), (ExitStatus::Killed, None));
    assert_eq!(status.exit_ok().unwrap_err().code(), None);
    assert_eq!(status.to_string(), "killed");
    process.kill().unwrap();
    assert_eq!(process.wait().unwrap(), ExitStatus::Killed);
}

#[test]
fn killing_a_child_that_has_ended_keeps_its_status() {
    let _guard = fresh();
    for code in [0, 3] {
        let mut process = child(0, code);
        process.kill().unwrap();
        assert_eq!(process.wait().unwrap(), ExitStatus::Exited(code as u8));
    }
}

#[test]
fn a_refused_kill_is_an_error() {
    let _guard = fresh();
    let mut process = child(2, 0);
    kernel(|k| k.kill_refusal = Some(EPERM));
    assert_eq!(
        process.kill().unwrap_err().raw_os_error(),
        Some(EPERM as i32)
    );
    assert_eq!(
        process.wait().unwrap(),
        ExitStatus::Exited(0),
        "it was not killed"
    );
}

#[test]
fn a_status_out_of_range_is_an_error_and_stays_one() {
    let _guard = fresh();
    // A program of the store that could not be loaded.
    let mut process = child(1, -8);
    for _ in 0..2 {
        assert_eq!(process.wait().unwrap_err().raw_os_error(), Some(-8));
        assert_eq!(process.try_wait().unwrap_err().raw_os_error(), Some(-8));
    }
    assert_eq!(kernel(|k| k.waits), 2);
    for code in [256, 512, i64::MAX, i64::MIN] {
        assert_eq!(
            child(0, code).wait().unwrap_err().kind(),
            ErrorKind::InvalidData
        );
    }
}
