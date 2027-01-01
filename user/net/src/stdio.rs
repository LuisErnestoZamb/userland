//! Ring-3 proof of `spawn_stdio` (94, reemplazo issue #78): a child with pipes as
//! its descriptors 0 and 1 answers its input until it ends, and has no other pipe
//! of the parent (`USER_STDIO_OK`).
//!
//! The parent keeps a third pipe, `secret`, and tells the child its number. The
//! child must not be able to use it, and the parent sees its end as soon as it
//! closes its own write end, while the child still lives. The child's input only
//! ends if it did not get the write end of that pipe either.

use userlib as sys;

use sys::Stdio;

use super::{die, expect};

/// This program again (`kernel/src/userland/spawn.rs::CHILD_IMAGE`).
const IMAGE_PATH: &[u8] = b"/CHILD.ELF";
const CHILD_TAG: &[u8] = b"stdio";
const INPUT: &[u8] = b"stdin of the child, until it ends\n";
/// What the child writes when its input is empty.
const EMPTY: &[u8] = b"no input\n";
/// Not text, which the console would refuse.
const LAST: &[u8] = &[0xff, 0x00];
const CAP: usize = 128;
const MAX_POLLS: u32 = 200_000;

struct Pipe {
    read: u64,
    write: u64,
}

impl Pipe {
    fn new() -> Self {
        let mut record = [0u8; sys::PIPE_FDS_LEN];
        expect(sys::pipe_create(&mut record) == 0, b"stdio: pipe_create");
        let word = |at: usize| u64::from_le_bytes(core::array::from_fn(|n| record[at + n]));
        Self {
            read: word(0),
            write: word(8),
        }
    }
}

fn close(fd: u64, what: &[u8]) {
    expect(sys::fs_close(fd as i64) == 0, what);
}

/// Repeat `call` while it answers `EAGAIN`.
fn poll(mut call: impl FnMut() -> i64) -> i64 {
    for _ in 0..MAX_POLLS {
        match call() {
            sys::EAGAIN => {
                let _ = sys::yield_now();
            }
            answer => return answer,
        }
    }
    die(b"stdio: a pipe made no progress")
}

fn write_all(mut bytes: &[u8], mut write: impl FnMut(&[u8]) -> i64) {
    while !bytes.is_empty() {
        let written = poll(|| write(bytes));
        expect(
            written > 0 && written as usize <= bytes.len(),
            b"stdio: write",
        );
        bytes = &bytes[written as usize..];
    }
}

/// Read until the end; the length.
fn read_all(buf: &mut [u8; CAP], mut read: impl FnMut(&mut [u8]) -> i64) -> usize {
    let mut total = 0;
    loop {
        expect(total < CAP, b"stdio: more bytes than were written");
        match poll(|| read(&mut buf[total..])) {
            0 => return total,
            n if n > 0 => total += n as usize,
            _ => die(b"stdio: read"),
        }
    }
}

/// If this process is the child of this proof, be it and never return. Before
/// `pipe::child_if_spawned`, which refuses a name that it does not know.
pub fn child_if_spawned() {
    let mut record = [0u8; sys::PROC_ARGS_RECORD_CAP];
    let len = sys::proc_args(&mut record);
    if len < 0 || record[5] != 2 {
        return;
    }
    // Two arguments: the header, two offsets, and the strings.
    let mut strings = record[12..len as usize].split(|byte| *byte == 0);
    if strings.next() != Some(CHILD_TAG) {
        return;
    }
    let secret = strings.next().unwrap_or_default();
    let secret = secret.iter().fold(0u64, |value, digit| {
        value * 16 + u64::from((*digit as char).to_digit(16).unwrap_or(0))
    });
    child(secret)
}

fn child(secret_write: u64) -> ! {
    // The parent's other pipe: its write end, and the read end next to it.
    let mut byte = [0u8; 1];
    for fd in [secret_write, secret_write - 1] {
        let fd = fd as i64;
        let used = [
            sys::fs_read(fd, &mut byte),
            sys::fs_write(fd, b"x"),
            sys::fs_close(fd),
        ];
        expect(used == [sys::EINVAL; 3], b"stdio: the child has the secret");
    }
    // One direction each.
    expect(sys::fs_write(0, b"x") == sys::EPERM, b"stdio: wrote to 0");
    expect(
        sys::fs_read(1, &mut byte) == sys::EPERM,
        b"stdio: read from 1",
    );

    // The first byte with the console's call, the others with the files'.
    let mut input = [0u8; CAP];
    let first = poll(|| sys::read(0, &mut input[..1]));
    expect(first == 0 || first == 1, b"stdio: read(0)");
    let mut rest = [0u8; CAP];
    let len = read_all(&mut rest, |buf| sys::fs_read(0, buf));
    if first == 0 {
        expect(len == 0, b"stdio: input after its end");
        // The error went nowhere: the parent asked for that.
        expect(sys::write(2, b"lost") == 4, b"stdio: write to nothing");
        write_all(EMPTY, |bytes| sys::write(1, bytes));
    } else {
        write_all(&input[..1], |bytes| sys::fs_write(1, bytes));
        write_all(&rest[..len], |bytes| sys::write(1, bytes));
    }
    write_all(LAST, |bytes| sys::write(1, bytes));

    // Closed is closed, and not the console.
    close(1, b"stdio: child close 1");
    expect(sys::fs_close(1) == sys::EINVAL, b"stdio: closed 1 twice");
    expect(
        sys::write(1, b"x") == sys::EINVAL,
        b"stdio: wrote to closed 1",
    );
    sys::exit(7)
}

/// `"stdio\0<fd in hexadecimal>\0"`.
fn child_argv(fd: u64) -> [u8; 15] {
    let mut argv = *b"stdio\000000000\0";
    for (n, digit) in argv[6..14].iter_mut().enumerate() {
        *digit = b"0123456789abcdef"[(fd >> (28 - 4 * n)) as usize & 15];
    }
    argv
}

/// Read the child's output to its end, compare it, and reap the child.
fn finish(pid: i64, output: u64, head: &[u8]) {
    let mut buf = [0u8; CAP];
    let len = read_all(&mut buf, |buf| sys::fs_read(output as i64, buf));
    expect(
        buf[..len].strip_suffix(LAST) == Some(head),
        b"stdio: the child's output differs",
    );
    close(output, b"stdio: close the output");
    reap(pid as u32);
}

/// Two children write to the same pipe, and the parent reads both answers
/// (issue #78): each child's output is `EMPTY` then `LAST`, in whatever order
/// the scheduler gives them, so the proof counts them rather than order them.
fn two_children_one_pipe(argv: &[u8]) {
    let output = Pipe::new();
    let stdio = [Stdio::Null, Stdio::Pipe(output.write), Stdio::Null];
    let first = sys::spawn_with_stdio(IMAGE_PATH, argv, stdio);
    expect(first > 0, b"stdio: the first child of a shared pipe");
    let second = sys::spawn_with_stdio(IMAGE_PATH, argv, stdio);
    expect(second > 0, b"stdio: the second child of a shared pipe");
    close(output.write, b"stdio: close the shared writer");

    let mut buf = [0u8; CAP];
    let len = read_all(&mut buf, |buf| sys::fs_read(output.read as i64, buf));
    close(output.read, b"stdio: close the shared reader");
    let count = |part: &[u8]| {
        buf[..len]
            .windows(part.len())
            .filter(|w| *w == part)
            .count()
    };
    expect(
        count(EMPTY) == 2 && count(LAST) == 2 && len == 2 * (EMPTY.len() + LAST.len()),
        b"stdio: the children's answers differ",
    );
    reap(first as u32);
    reap(second as u32);
}

/// Wait for the child to end, and check its exit code.
fn reap(pid: u32) {
    for _ in 0..MAX_POLLS {
        match sys::waitpid(pid, 0) {
            sys::EBUSY => {
                let _ = sys::yield_now();
            }
            code => return expect(code == 7, b"stdio: the child's exit code"),
        }
    }
    die(b"stdio: the child did not end");
}

/// One end with three owners: the parent and two children that get it as their
/// input. Its writer is closed, so each child reads nothing and ends (the kernel
/// gives an end to as many owners as memory allows, issue #78).
fn three_owners(argv: &[u8]) {
    let quiet = Pipe::new();
    close(quiet.write, b"stdio: close the quiet writer");
    let stdio = [Stdio::Pipe(quiet.read), Stdio::Null, Stdio::Null];
    let first = sys::spawn_with_stdio(IMAGE_PATH, argv, stdio);
    expect(first > 0, b"stdio: the first child of an end");
    let second = sys::spawn_with_stdio(IMAGE_PATH, argv, stdio);
    expect(second > 0, b"stdio: a third owner of an end");
    close(quiet.read, b"stdio: close the quiet reader");
    reap(first as u32);
    reap(second as u32);
}

/// Maps that make no process.
fn refusals(argv: &[u8], input: &Pipe, output: &Pipe) {
    let gone = Pipe::new();
    close(gone.read, b"stdio: close a read end");
    close(gone.write, b"stdio: close a write end");
    for (stdio, errno) in [
        // The wrong end.
        (
            [Stdio::Pipe(input.write), Stdio::Null, Stdio::Null],
            sys::EPERM,
        ),
        (
            [Stdio::Null, Stdio::Pipe(output.read), Stdio::Null],
            sys::EPERM,
        ),
        (
            [Stdio::Null, Stdio::Null, Stdio::Pipe(output.read)],
            sys::EPERM,
        ),
        // Closed, never made, and no pipe.
        (
            [Stdio::Pipe(gone.read), Stdio::Null, Stdio::Null],
            sys::EINVAL,
        ),
        (
            [
                Stdio::Null,
                Stdio::Pipe(sys::PIPE_FD_TAG | 0x3f),
                Stdio::Null,
            ],
            sys::EINVAL,
        ),
        ([Stdio::Null, Stdio::Null, Stdio::Pipe(1)], sys::EINVAL),
    ] {
        expect(
            sys::spawn_with_stdio(IMAGE_PATH, argv, stdio) == errno,
            b"stdio: a wrong map was not refused",
        );
    }
}

/// The parent. Returns after `USER_STDIO_OK`.
pub fn prove() {
    let (input, output, secret) = (Pipe::new(), Pipe::new(), Pipe::new());
    let argv = child_argv(secret.write);
    refusals(&argv, &input, &output);

    let stdio = [
        Stdio::Pipe(input.read),
        Stdio::Pipe(output.write),
        Stdio::Inherit,
    ];
    let pid = sys::spawn_with_stdio(IMAGE_PATH, &argv, stdio);
    expect(pid > 0, b"stdio: spawn");
    close(input.read, b"stdio: close the child's input");
    close(output.write, b"stdio: close the child's output");
    // Nobody else writes to it, although the child lives.
    close(secret.write, b"stdio: close the secret");
    expect(
        sys::fs_read(secret.read as i64, &mut [0u8; 1]) == 0,
        b"stdio: the child keeps the secret open",
    );
    write_all(INPUT, |bytes| sys::fs_write(input.write as i64, bytes));
    close(input.write, b"stdio: end the input");
    finish(pid, output.read, INPUT);
    three_owners(&argv);
    two_children_one_pipe(&argv);

    // Without an input, and with the error thrown away.
    let output = Pipe::new();
    let stdio = [Stdio::Null, Stdio::Pipe(output.write), Stdio::Null];
    let pid = sys::spawn_with_stdio(IMAGE_PATH, &argv, stdio);
    expect(pid > 0, b"stdio: spawn without input");
    close(output.write, b"stdio: close the second output");
    finish(pid, output.read, EMPTY);
    close(secret.read, b"stdio: close the secret's read end");

    sys::write_str("USER_STDIO_OK\n");
}
