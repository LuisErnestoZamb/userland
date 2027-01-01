//! Host proof for the exact generated random, args and fs backends (patches
//! `0009`, `0010`, `0013`, `0022` and `0031`) and the errno table (`0002`, `0012` and `0013`) over a fake kernel that models the live rules of
//! `kernel/src/userland/fs.rs`, `d5b.rs` and `spawn.rs` for those calls.

#![feature(core_io_borrowed_buf)]
#![feature(io_error_input_output_error, io_error_uncategorized)]
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BorrowedBuf, ErrorKind, SeekFrom};
use std::mem::MaybeUninit;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

pub use std::{ffi, fmt, fs, hash, path};

/// std's `io`, plus the crate-internal `const_error!` the backends use.
pub mod io {
    pub use std::io::{BorrowedCursor, Error, ErrorKind, IoSlice, IoSliceMut, Result, SeekFrom};

    macro_rules! const_error {
        ($kind:expr, $message:expr $(,)?) => {
            std::io::Error::new($kind, $message)
        };
    }
    pub(crate) use const_error;
}

mod sys;
use sys::args::reemplazo as args;
use sys::error;
use sys::fs::reemplazo as backend;
use sys::random::reemplazo as random;

#[derive(Default)]
struct Kernel {
    /// Files, and directories without data.
    files: BTreeMap<Vec<u8>, Vec<u8>>,
    dirs: BTreeSet<Vec<u8>>,
    open: BTreeMap<u64, (Vec<u8>, u64, usize)>,
    next_fd: u64,
    record: Vec<u8>,
    random_result: Option<i64>,
    random_calls: Vec<u64>,
    unlink_result: Option<i64>,
    /// The name after which each cursor that `readdir` gave goes on: cursor `n` is
    /// `cursors[n - 1]`. So a cursor is no count of entries, as in the kernel.
    cursors: Vec<Vec<u8>>,
    readdir_calls: usize,
    /// The call of `readdir` that fails with `EIO`.
    readdir_fails: Option<usize>,
}

static KERNEL: Mutex<Option<Kernel>> = Mutex::new(None);
static SERIAL: Mutex<()> = Mutex::new(());

fn kernel<T>(f: impl FnOnce(&mut Kernel) -> T) -> T {
    f(KERNEL.lock().unwrap().get_or_insert_with(Kernel::default))
}

fn fresh() -> MutexGuard<'static, ()> {
    let guard = SERIAL.lock().unwrap_or_else(|poison| poison.into_inner());
    *KERNEL.lock().unwrap() = None;
    kernel(|k| {
        k.files.insert(b"/".to_vec(), Vec::new());
        k.dirs.insert(b"/".to_vec());
        k.next_fd = 0x4000_0000;
    });
    guard
}

/// # Safety
///
/// `address` and `length` name a live buffer of the harness, which holds
/// the whole of it for `'a`.
unsafe fn bytes<'a>(address: u64, length: u64) -> &'a [u8] {
    // SAFETY: the caller's contract above: the range is a live buffer of this
    // harness for `'a`, and nothing else writes it meanwhile.
    unsafe { std::slice::from_raw_parts(address as *const u8, length as usize) }
}

/// # Safety
///
/// As `bytes`, and nothing else reads or writes the range for `'a`.
unsafe fn bytes_mut<'a>(address: u64, length: u64) -> &'a mut [u8] {
    // SAFETY: the caller's contract above: an exclusive live buffer of this
    // harness for `'a`.
    unsafe { std::slice::from_raw_parts_mut(address as *mut u8, length as usize) }
}

/// `vfs::mkdir` and `vfs::rmdir`, with the checks of their system calls.
fn change_directory(k: &mut Kernel, path: &[u8], make: bool) -> i64 {
    let slash = path.iter().rposition(|&byte| byte == b'/').unwrap();
    let parent = &path[..slash.max(1)];
    if k.files.contains_key(parent) && !k.dirs.contains(parent) {
        return -20;
    }
    if make {
        if k.files.contains_key(path) {
            return -17;
        }
        if !k.dirs.contains(parent) {
            return -14;
        }
        k.files.insert(path.to_vec(), Vec::new());
        k.dirs.insert(path.to_vec());
        return 0;
    }
    if !k.files.contains_key(path) {
        return -14;
    }
    if !k.dirs.contains(path) {
        return -20;
    }
    if k.open.values().any(|(open, ..)| open == path) {
        return -16;
    }
    let below = [path, b"/"].concat();
    if k.files.keys().any(|name| name.starts_with(&below)) {
        return -39;
    }
    k.files.remove(path);
    k.dirs.remove(path);
    0
}

/// What a file holds, as in the kernel: a write goes in whole or not at all.
const FILE_CAP: usize = 32 * 1024;

#[unsafe(no_mangle)]
extern "C" fn reemplazo_harness_syscall(nr: u64, a1: u64, a2: u64, a3: u64, a4: u64) -> i64 {
    const EINVAL: i64 = -1;
    const EPERM: i64 = -13;
    const ENOSPC: i64 = -28;
    // SAFETY: every pointer comes from a live buffer of the backend under
    // test, with the length it passed; a wrong length is the backend's bug.
    kernel(|k| unsafe {
        match nr {
            10 => {
                let path = bytes(a1, a2).to_vec();
                if a3 & (0x40 | 0x80) == 0x80 {
                    return EINVAL;
                }
                if a3 & 0x80 != 0 && k.files.contains_key(&path) {
                    return -17;
                }
                if !k.files.contains_key(&path) {
                    if a3 & 0x40 == 0 {
                        return EINVAL;
                    }
                    k.files.insert(path.clone(), Vec::new());
                }
                if a3 & 0x200 != 0 {
                    k.files.get_mut(&path).unwrap().clear();
                }
                k.next_fd += 1;
                k.open.insert(k.next_fd, (path, a3, 0));
                k.next_fd as i64
            }
            11 => k.open.remove(&a1).map_or(EINVAL, |_| 0),
            12..=15 | 46 | 47 => {
                let Some((path, flags, offset)) = k.open.get_mut(&a1) else {
                    return EINVAL;
                };
                let access = *flags & 3;
                let data = k.files.get_mut(path).unwrap();
                match nr {
                    12 if access == 1 => EPERM,
                    12 => {
                        let count = (a3 as usize).min(data.len().saturating_sub(*offset));
                        bytes_mut(a2, count as u64).copy_from_slice(&data[*offset..][..count]);
                        *offset += count;
                        count as i64
                    }
                    13 if access == 0 => EPERM,
                    13 => {
                        if *flags & 0x400 != 0 {
                            *offset = data.len();
                        }
                        let end = *offset + a3 as usize;
                        if end > FILE_CAP {
                            return ENOSPC;
                        }
                        if end > data.len() {
                            data.resize(end, 0);
                        }
                        data[*offset..end].copy_from_slice(bytes(a2, a3));
                        *offset = end;
                        a3 as i64
                    }
                    14 => {
                        let out = bytes_mut(a2, a3);
                        out[..16].fill(0);
                        out[..8].copy_from_slice(&(data.len() as u64).to_le_bytes());
                        out[8] = u8::from(k.dirs.contains(path));
                        16
                    }
                    15 => {
                        k.readdir_calls += 1;
                        if k.readdir_fails == Some(k.readdir_calls) {
                            return -5;
                        }
                        let cursor = &mut *(a4 as *mut u64);
                        if a3 < 64 || *cursor > k.cursors.len() as u64 {
                            return EINVAL;
                        }
                        let out = bytes_mut(a2, a3);
                        let mut used = 0;
                        let after = match *cursor {
                            0 => b"/".to_vec(),
                            given => k.cursors[given as usize - 1].clone(),
                        };
                        for name in k.files.keys().filter(|name| **name > after) {
                            let Some(record) = out.get_mut(used..used + 64) else {
                                break;
                            };
                            k.cursors.push(name.clone());
                            *cursor = k.cursors.len() as u64;
                            record.fill(0);
                            record[0] = u8::from(k.dirs.contains(name));
                            record[1] = (name.len() - 1) as u8;
                            record[2..1 + name.len()].copy_from_slice(&name[1..]);
                            used += 64;
                        }
                        used as i64
                    }
                    46 => {
                        let base = [0, *offset as i64, data.len() as i64][a3 as usize];
                        let next = base + a2 as i64;
                        if !(0..=FILE_CAP as i64).contains(&next) {
                            return EINVAL;
                        }
                        *offset = next as usize;
                        next
                    }
                    _ => {
                        if access == 0 {
                            return EPERM;
                        }
                        data.resize(a2 as usize, 0);
                        0
                    }
                }
            }
            45 => {
                k.random_calls.push(a2);
                bytes_mut(a1, a2).fill(0x5a);
                k.random_result.unwrap_or(a2 as i64)
            }
            48 if k.unlink_result.is_some() => k.unlink_result.unwrap(),
            48 => k.files.remove(bytes(a1, a2)).map_or(EINVAL, |_| 0),
            49 => match k.files.remove(bytes(a1, a2)) {
                Some(data) => {
                    k.files.insert(bytes(a3, a4).to_vec(), data);
                    0
                }
                None => EINVAL,
            },
            91 | 92 => change_directory(k, bytes(a1, a2), nr == 91),
            50 => {
                if a2 < k.record.len() as u64 {
                    return EINVAL;
                }
                bytes_mut(a1, k.record.len() as u64).copy_from_slice(&k.record);
                k.record.len() as i64
            }
            _ => -38,
        }
    })
}

fn options(set: impl FnOnce(&mut backend::OpenOptions)) -> backend::OpenOptions {
    let mut options = backend::OpenOptions::new();
    set(&mut options);
    options
}

fn create(path: &str, data: &[u8]) {
    let opts = options(|o| {
        o.write(true);
        o.create(true);
        o.truncate(true);
    });
    let file = backend::File::open(Path::new(path), &opts).unwrap();
    assert_eq!(file.write(data).unwrap(), data.len());
}

fn read_only(path: &str) -> std::io::Result<backend::File> {
    backend::File::open(Path::new(path), &options(|o| o.read(true)))
}

fn open_count() -> usize {
    kernel(|k| k.open.len())
}

#[test]
fn write_then_read_and_every_descriptor_is_closed() {
    let _serial = fresh();
    create("/a", b"hello");
    let mut out = [0u8; 16];
    let file = read_only("/a").unwrap();
    assert_eq!(file.read(&mut out).unwrap(), 5);
    assert_eq!(&out[..5], b"hello");
    assert_eq!(file.read(&mut out).unwrap(), 0);
    drop(file);
    assert_eq!(open_count(), 0);
}

#[test]
fn open_options_map_to_kernel_flags() {
    let _serial = fresh();
    create("/a", b"x");
    let flags = |opts: backend::OpenOptions| {
        let _file = backend::File::open(Path::new("/a"), &opts).unwrap();
        kernel(|k| k.open.values().next().unwrap().1)
    };
    assert_eq!(flags(options(|o| o.read(true))), 0);
    assert_eq!(flags(options(|o| o.write(true))), 1);
    assert_eq!(flags(options(|o| o.append(true))), 1 | 0x400);
    assert_eq!(
        flags(options(|o| {
            o.read(true);
            o.write(true);
            o.create(true);
        })),
        2 | 0x40
    );
}

#[test]
fn invalid_options_never_reach_the_kernel() {
    let _serial = fresh();
    let kind = |opts| backend::File::open(Path::new("/n"), &opts).unwrap_err().kind();
    assert_eq!(kind(options(|_| ())), ErrorKind::InvalidInput);
    let truncate_reading = options(|o| {
        o.read(true);
        o.truncate(true);
    });
    assert_eq!(kind(truncate_reading), ErrorKind::InvalidInput);
    let exclusive_reading = options(|o| {
        o.read(true);
        o.create_new(true);
    });
    assert_eq!(kind(exclusive_reading), ErrorKind::InvalidInput);
    assert!(kernel(|k| !k.files.contains_key(&b"/n"[..])));
}

#[test]
fn kernel_errno_reaches_the_error() {
    let _serial = fresh();
    assert_eq!(read_only("/missing").err().unwrap().raw_os_error(), Some(-1));
}

/// What the errno `raw` becomes: its kind and its message.
fn decoded(raw: i32) -> (ErrorKind, String) {
    struct Message(i32);
    impl fmt::Display for Message {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            error::format_error(self.0, f)
        }
    }
    (error::decode_error_kind(raw), Message(raw).to_string())
}

#[test]
fn eio_is_an_input_output_error() {
    let _serial = fresh();
    kernel(|k| k.unlink_result = Some(-5));
    let raw = backend::unlink(Path::new("/a")).unwrap_err().raw_os_error().unwrap();
    assert_eq!(raw, -5);
    assert_eq!(decoded(raw), (ErrorKind::InputOutputError, "input/output error".into()));
}

#[test]
fn e2big_is_an_argument_list_too_long() {
    assert_eq!(decoded(-7), (ErrorKind::ArgumentListTooLong, "argument list too long".into()));
}

/// Upstream has no kind for ENOEXEC; the message tells it from an unknown errno.
#[test]
fn enoexec_is_uncategorized_as_upstream() {
    assert_eq!(decoded(-8), (ErrorKind::Uncategorized, "exec format error".into()));
}

/// The kind that the kernel's answer to a refused call becomes.
fn refused<T>(result: std::io::Result<T>) -> ErrorKind {
    decoded(result.err().unwrap().raw_os_error().unwrap()).0
}

#[test]
fn a_write_into_a_full_file_is_storage_full() {
    let _serial = fresh();
    create("/full", &[b'x'; FILE_CAP]);
    let file = backend::File::open(Path::new("/full"), &options(|o| o.append(true))).unwrap();
    let raw = file.write(b"y").unwrap_err().raw_os_error().unwrap();
    assert_eq!(decoded(raw), (ErrorKind::StorageFull, "no space left on device".into()));
    assert_eq!(kernel(|k| k.files[&b"/full"[..]].len()), FILE_CAP);
}

#[test]
fn create_new_makes_a_file_once_and_never_touches_what_is_there() {
    let _serial = fresh();
    let exclusive = || {
        options(|o| {
            o.write(true);
            o.create_new(true);
            // Ignored, as upstream documents.
            o.create(true);
            o.truncate(true);
        })
    };
    let file = backend::File::open(Path::new("/new"), &exclusive()).unwrap();
    assert_eq!(kernel(|k| k.open.values().next().unwrap().1), 1 | 0x40 | 0x80);
    file.write(b"first").unwrap();
    drop(file);
    let again = backend::File::open(Path::new("/new"), &exclusive());
    assert_eq!(refused(again), ErrorKind::AlreadyExists);
    assert_eq!(kernel(|k| k.files[&b"/new"[..]].clone()), b"first");
    backend::DirBuilder::new().mkdir(Path::new("/dir")).unwrap();
    let over_directory = backend::File::open(Path::new("/dir"), &exclusive());
    assert_eq!(refused(over_directory), ErrorKind::AlreadyExists);
    assert_eq!(open_count(), 0);
}

#[test]
fn mkdir_makes_a_directory_and_says_why_not() {
    let _serial = fresh();
    let mkdir = |path: &str| backend::DirBuilder::new().mkdir(Path::new(path));
    mkdir("/dir").unwrap();
    assert!(backend::stat(Path::new("/dir")).unwrap().file_type().is_dir());
    let listed = backend::readdir(Path::new("/")).unwrap().next().unwrap().unwrap();
    assert!(listed.file_type().unwrap().is_dir());
    mkdir("/dir/inner").unwrap();
    assert_eq!(refused(mkdir("/dir")), ErrorKind::AlreadyExists);
    assert_eq!(refused(mkdir("/none/inner")), ErrorKind::NotFound);
    create("/file", b"x");
    assert_eq!(refused(mkdir("/file")), ErrorKind::AlreadyExists);
    assert_eq!(refused(mkdir("/file/inner")), ErrorKind::NotADirectory);
}

#[test]
fn rmdir_removes_only_an_empty_directory() {
    let _serial = fresh();
    let rmdir = |path: &str| backend::rmdir(Path::new(path));
    backend::DirBuilder::new().mkdir(Path::new("/dir")).unwrap();
    create("/dir/file", b"x");
    assert_eq!(refused(rmdir("/dir")), ErrorKind::DirectoryNotEmpty);
    assert_eq!(refused(rmdir("/dir/file")), ErrorKind::NotADirectory);
    backend::unlink(Path::new("/dir/file")).unwrap();
    let open = read_only("/dir").unwrap();
    assert_eq!(refused(rmdir("/dir")), ErrorKind::ResourceBusy);
    drop(open);
    rmdir("/dir").unwrap();
    assert_eq!(refused(rmdir("/dir")), ErrorKind::NotFound);
}

#[test]
fn the_errnos_of_directories_have_a_message() {
    let messages = [-17, -20, -39].map(|raw| decoded(raw).1);
    assert_eq!(messages, ["file exists", "not a directory", "directory not empty"]);
}

#[test]
fn seek_tell_truncate_and_metadata() {
    let _serial = fresh();
    create("/a", b"0123456789");
    let opts = options(|o| {
        o.read(true);
        o.write(true);
    });
    let file = backend::File::open(Path::new("/a"), &opts).unwrap();
    assert_eq!(file.seek(SeekFrom::End(-3)).unwrap(), 7);
    assert_eq!(file.tell().unwrap(), 7);
    assert_eq!(file.seek(SeekFrom::Start(2)).unwrap(), 2);
    assert!(file.seek(SeekFrom::Current(-3)).is_err());
    assert!(file.seek(SeekFrom::Start(u64::MAX)).is_err());
    file.truncate(4).unwrap();
    let attr = file.file_attr().unwrap();
    assert_eq!(attr.size(), 4);
    assert!(attr.file_type().is_file());
    assert!(backend::stat(Path::new("/")).unwrap().file_type().is_dir());
}

#[test]
fn read_buf_appends_what_was_read() {
    let _serial = fresh();
    create("/a", b"abc");
    let mut storage = [MaybeUninit::<u8>::uninit(); 8];
    let mut buffer = BorrowedBuf::from(&mut storage[..]);
    read_only("/a").unwrap().read_buf(buffer.unfilled()).unwrap();
    assert_eq!(buffer.filled(), b"abc");
}

#[test]
fn readdir_rename_and_unlink() {
    let _serial = fresh();
    create("/a", b"1");
    backend::rename(Path::new("/a"), Path::new("/b")).unwrap();
    let entries: Vec<_> = backend::readdir(Path::new("/")).unwrap().map(Result::unwrap).collect();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].file_name(), "b");
    assert_eq!(entries[0].path(), Path::new("/b"));
    assert!(entries[0].file_type().unwrap().is_file());
    backend::unlink(Path::new("/b")).unwrap();
    assert!(backend::unlink(Path::new("/b")).is_err());
    assert_eq!(open_count(), 0);
}

/// The names in `/`, in the order of the listing.
fn names() -> Vec<String> {
    let name = |entry: std::io::Result<backend::DirEntry>| entry.unwrap().file_name();
    let listing = backend::readdir(Path::new("/")).unwrap();
    listing.map(|entry| name(entry).into_string().unwrap()).collect()
}

/// Makes `count` files in `/` and returns their names.
fn many(count: usize) -> Vec<String> {
    let all: Vec<String> = (0..count).map(|index| format!("F{index:04}")).collect();
    for name in &all {
        create(&format!("/{name}"), b"");
    }
    all
}

#[test]
fn readdir_gives_every_entry_however_many_there_are() {
    for count in [0, 1, 31, 32, 33, 64, 1000] {
        let _serial = fresh();
        let all = many(count);
        assert_eq!(names(), all);
        assert_eq!(open_count(), 0);
        // The last call is the one that gives nothing.
        assert_eq!(kernel(|k| k.readdir_calls), count.div_ceil(32) + 1);
    }
}

#[test]
fn readdir_closes_the_directory_at_its_end_and_stays_there() {
    let _serial = fresh();
    let empty = backend::readdir(Path::new("/")).unwrap();
    assert_eq!(open_count(), 0);
    drop(empty);
    many(1);
    let mut listing = backend::readdir(Path::new("/")).unwrap();
    assert!(listing.next().unwrap().is_ok());
    assert_eq!(open_count(), 1);
    assert!(listing.next().is_none());
    assert_eq!(open_count(), 0);
    many(2);
    assert!(listing.next().is_none());
    // One that is dropped before its end closes it too.
    drop(backend::readdir(Path::new("/")).unwrap());
    assert_eq!(open_count(), 0);
}

#[test]
fn readdir_goes_on_while_its_entries_are_removed() {
    let _serial = fresh();
    let all = many(100);
    let mut removed = Vec::new();
    for entry in backend::readdir(Path::new("/")).unwrap() {
        let entry = entry.unwrap();
        backend::unlink(&entry.path()).unwrap();
        removed.push(entry.file_name().into_string().unwrap());
    }
    assert_eq!(removed, all);
    assert!(names().is_empty());
}

#[test]
fn a_listing_that_cannot_go_on_is_an_error_and_no_short_one() {
    let _serial = fresh();
    many(100);
    kernel(|k| k.readdir_fails = Some(2));
    let mut listing = backend::readdir(Path::new("/")).unwrap();
    assert!(listing.by_ref().take(32).all(|entry| entry.is_ok()));
    assert_eq!(refused(listing.next().unwrap()), ErrorKind::InputOutputError);
    assert!(listing.next().is_none());
    assert_eq!(open_count(), 0);
    kernel(|k| k.readdir_fails = Some(k.readdir_calls + 1));
    assert_eq!(refused(backend::readdir(Path::new("/"))), ErrorKind::InputOutputError);
    assert_eq!(open_count(), 0);
}

#[test]
fn random_splits_at_the_kernel_cap() {
    let _serial = fresh();
    let mut bytes = vec![0; 64 * 1024 + 3];
    random::fill_bytes(&mut bytes);
    assert!(bytes.iter().all(|&byte| byte == 0x5a));
    assert_eq!(kernel(|k| k.random_calls.clone()), [64 * 1024, 3]);
}

#[test]
fn random_refusal_is_loud() {
    let _serial = fresh();
    kernel(|k| k.random_result = Some(-1));
    assert!(std::panic::catch_unwind(|| random::fill_bytes(&mut [0; 4])).is_err());
}

#[test]
fn args_record_is_parsed_and_a_bad_one_gives_none() {
    let _serial = fresh();
    let mut record = b"ARGV\x01\x02\x00\x00".to_vec();
    record.extend_from_slice(&[12, 0, 14, 0]);
    record.extend_from_slice(b"a\0bc\0");
    kernel(|k| k.record = record.clone());
    assert_eq!(args::args().0, ["a", "bc"]);
    record.pop();
    kernel(|k| k.record = record);
    assert!(args::args().0.is_empty());
}

/// The record of the kernel's `sys_proc_args`.
fn args_record(strings: &[String]) -> Vec<u8> {
    let [low, high] = (strings.len() as u16).to_le_bytes();
    let mut record = [&b"ARGV\x01"[..], &[low, 0, high]].concat();
    let mut at = 8 + 2 * strings.len();
    for string in strings {
        record.extend_from_slice(&(at as u16).to_le_bytes());
        at += string.len() + 1;
    }
    for string in strings {
        record.extend_from_slice(string.as_bytes());
        record.push(0);
    }
    record
}

#[test]
fn args_have_no_limit_but_the_kernels() {
    let _serial = fresh();
    // Few and long, more than one byte counts, and the largest record there is:
    // 16 KiB of empty arguments.
    let long = vec!["program".to_string(), "x".repeat(16_000)];
    let many = (0..1000).map(|n| format!("argument {n}")).collect();
    let empty = vec![String::new(); 16 * 1024];
    for sent in [long, many, empty] {
        kernel(|k| k.record = args_record(&sent));
        let sent: Vec<std::ffi::OsString> = sent.into_iter().map(Into::into).collect();
        let got = args::args().0;
        assert!(got == sent, "{} of {}", got.len(), sent.len());
    }
}
