# S0 patched `rust-src` substrate

This workspace patches a disposable copy of the pinned nightly's `rust-src`.
The installed toolchain is never edited. The upstream changes are a **sorted
patch series**, applied in C-locale lexical order:

| Patch | What it adds upstream |
|---|---|
| `patches/0001-std-alloc-reemplazo-s0.patch` | the `target_os = "reemplazo"` allocator dispatch arm and its compile-only, always-allocation-failing module (**S0**) |
| `patches/0002-std-io-error-reemplazo-s1.patch` | the `target_os = "reemplazo"` arm of `sys/io/error` and the four-function `sys/io/error/reemplazo.rs` backend (**D2**) |
| `patches/0003-std-thread-local-key-reemplazo-s1.patch` | the `target_os = "reemplazo"` arm of `sys/thread_local`'s key dispatch and the **per-thread** `sys/thread_local/key/reemplazo.rs` backend (**D3**, extended for issue #2): process-global key identities, one value table per thread at the kernel-published `IA32_FS_BASE`, and the main table's lazy `tls_set` publication |
| `patches/0004-std-random-reemplazo-s1.patch` | the `target_os = "reemplazo"` arm of `sys/random` and its `sys/random/reemplazo.rs` backend — a fail-closed `fill_bytes` and an allocation-free `hashmap_random_keys` (**D3b**) |
| `patches/0005-std-alloc-reemplazo-s1.patch` | the mapping-backed `sys/alloc/reemplazo` implementation over live `mmap`/`munmap`, with the cfg-gated host syscall seam (**D4**) |
| `patches/0006-std-time-thread-reemplazo-s1.patch` | the **one shared syscall seam** `sys/reemplazo.rs` (D-23), the `target_os = "reemplazo"` arms of `sys/time` and `sys/thread`, their `Instant`/`SystemTime`/`sleep` backends over clock syscalls 42–44, and D4's alloc backend re-pointed at the shared seam (**D5a**) |
| `patches/0007-std-threads-reemplazo-s2.patch` | the S2 thread/futex/sync backends (**D6 + UAL-8**): the full `sys/thread/reemplazo` (`Thread`/`Thread::new`/`join`/entry trampoline/`available_parallelism`/`yield_now` over syscalls 52–54, `sleep` kept, and `Thread::new` zeroing each thread's TLS block and calling `key::thread_create_begin`), the new `sys/sync/futex/reemplazo.rs` over 56/57, the `target_os = "reemplazo"` arms selecting the shared futex `Mutex`/`Condvar`/`RwLock`/`Once`/`Parker`, and — because `thread_create` needs a fourth register (`tls` in `r10`) — the seam's `reemplazo_syscall4` (still one `int 0x80`, one harness extern). The `singlethread` removal itself is a tracked-file edit in the same commit, not a patch |
| `patches/0008-std-stdio-tls-reemplazo-s1.patch` | the seam's **three-register** form `reemplazo_syscall3` (still one `int 0x80`, one harness extern — `write`/`read` carry the length in `rdx`), the `target_os = "reemplazo"` arm and `sys/stdio/reemplazo.rs` backend (S1's console `stdin`/`stdout`/`stderr` over syscalls 0/4), `run_dtors` — the TLS-destructor walk `0003` deferred to UAL-8, now walking the **calling thread's** table only (issue #2) — with its `pub(crate)` re-export, and `sys/exit`'s reemplazo arm (the walk's process-exit caller, kernel exit 1) |
| `patches/0009-std-random-args-reemplazo-s1.patch` | `sys/random/reemplazo.rs` now draws from `random_bytes` (45), so `HashMap` seeds are real, and `sys/args/reemplazo.rs` reads the `proc_args` record (50) |
| `patches/0010-std-fs-reemplazo-s1.patch` | the `target_os = "reemplazo"` arm of `sys/fs` and its backend over 10–15 and 46–49. What the kernel does not offer (links, times, locks, duplicate, sync, a working directory) is `Unsupported`, and so were `create_dir`, `remove_dir` and `create_new` until `0013`. `env` and `paths` stay on upstream's `unsupported` arm: the kernel carries no environment and no working directory. `python3 d5b-harness/run.py` is the host proof of both patches |
| `patches/0011-std-alloc-arena-reemplazo-s1.patch` | `sys/alloc/reemplazo` with an arena and a free list instead of one mapping per allocation (issue #78, S1), locked with the futex calls 56/57 |
| `patches/0012-std-io-error-exec-reemplazo-s1.patch` | `EIO`, `E2BIG` and `ENOEXEC` in `sys/io/error/reemplazo.rs`, with the kinds of upstream's `sys/io/error/unix.rs` (issue #78, S1): `InputOutputError`, `ArgumentListTooLong`, and `Uncategorized` for `ENOEXEC`, which upstream does not map. `python3 d5b-harness/run.py` is the host proof |
| `patches/0013-std-fs-dirs-excl-reemplazo-s1.patch` | `create_dir` and `remove_dir` over 91 and 92, and `create_new` over `open`'s `O_EXCL` (issue #78, S1), with `EEXIST`, `ENOTDIR` and `ENOTEMPTY` as `AlreadyExists`, `NotADirectory` and `DirectoryNotEmpty`. `remove_dir_all`, `canonicalize`, file times and `sync_all` stay `Unsupported`. `python3 d5b-harness/run.py` is the host proof |
| `patches/0014-std-futex-relative-timeout-reemplazo-s2.patch` | `futex_wait` passes the timeout itself, in nanoseconds, as syscall 56 expects (issue #78, S2). `0007` passed a `clock_monotonic` reading, and the kernel added its own clock again, so every wait with a timeout also lasted the uptime. A zero timeout goes as 1 ns, because 0 means no deadline. `python3 thread-harness/run.py` is the host proof |
| `patches/0015-std-thread-detach-reemplazo-s2.patch` | a `Thread` dropped without `join` is detached with `thread_detach` (93), so its place is free when it ends (issue #78, S2). Its stack goes to a list, kept in the stacks' own TLS blocks, and each later spawn or detach frees those whose thread the kernel no longer knows. A spawn that finds the table full while a detached thread is there tries again up to ten times, 1 ms apart: a finished `thread::scope` can be ahead of the end of its threads. `python3 thread-harness/run.py` is the host proof |
| `patches/0016-std-thread-stack-guard-reemplazo-s2.patch` | a page that is never mapped below each thread's stack, so an overflow is a page fault that ends the process (issue #78, S2). A stack is a mapping of its own over `mmap` and `munmap` (31, 32), with the TLS block above it instead of below. The guard is a mapping released right after the stack was mapped above it: the kernel never gives out an address twice. The stacks of ended threads are kept for the next ones, up to three of at most 96 KiB, so that starting threads does not use up the addresses. `python3 thread-harness/run.py` is the host proof |
| `patches/0017-std-start-reemplazo-s3.patch` | the `target_os = "reemplazo"` arm of `sys/pal`, with the entry point `reemplazo_start` of a program with an ordinary `fn main` (issue #78, S3): it calls the compiler's `main`, which goes through `lang_start`, and gives the status to `sys::exit`. The rest is `sys/pal/unsupported/common.rs`, as before. The name is not `_start` on purpose: the linker would find that in `std` for every image, and the link gate's empty image would no longer be one. `python3 link-harness/run.py` checks the entry; `std-smoke` runs it |
| `patches/0018-std-process-reemplazo-s3.patch` | the `target_os = "reemplazo"` arm of `sys/process` and its backend over `spawn_path`, `waitpid` and `kill` (61, 23, 24), and an exit status of 0 to 255 in `sys/exit.rs` (issue #78, S3). The kernel gives the status and the errno in one register, drops the arguments after the fourth, and leaves the status 0 after a `kill`: the backend tells these apart. Streams are inherited; anything else, an environment and a directory are `Unsupported`. `python3 process-harness/run.py` is the host proof |
| `patches/0019-std-pipe-reemplazo-s3.patch` | the `target_os = "reemplazo"` arm of `sys/pipe` and its backend over `pipe_create`, `close`, `read` and `write` (60, 11 to 13), whose calls never wait (issue #78, S3): on `EAGAIN` it lets the others run and asks again, and after 32 times it sleeps 1 ms between tries. `EPERM` from a write is `BrokenPipe`, and `try_clone` is `Unsupported`. The patch has no limit of pipes: since issue #92 the kernel makes them while there is memory, and then `io::pipe` gives `ENOMEM`; the comment in the patch about eight pipes and `EPERM` is from before. `python3 pipe-harness/run.py` is the host proof |
| `patches/0020-std-stdio-pipe-wait-reemplazo-s3.patch` | `println!` and `stdin` wait too when they are a pipe (issue #78, S3): `write` (0) and `read` (4) then answer `EAGAIN`, which `0008` gave as an error. The wait of `0019` moves to `sys/pipe/reemplazo_wait.rs`, and both use it. It has a limit: after 60 s of only `EAGAIN` it is `TimedOut`, also for `io::pipe`. A print that fails after some bytes gives their count, as `Write` asks. `python3 pipe-harness/run.py` is the host proof |
| `patches/0021-std-process-output-reemplazo-s3.patch` | `Command::output`, `Stdio::piped` and `Stdio::null` (issue #78, S3): every child starts with `spawn_stdio` (94), whose six arguments need `reemplazo_syscall6` in the seam, and `spawn` closes the child's ends as soon as the kernel gave them. `output` and `wait_with_output` read both pipes in turns, never waiting for one while the other has bytes; the limit of `0020` (60 s, `TimedOut`) is for a time without a byte from either, and it is an error of `wait_with_output` where upstream panics. A write without a reader (`EPERM`) is `BrokenPipe` for `println!` and `eprintln!` too, as for `io::pipe`. A `File`, an existing pipe and this process's own `Stdout` or `Stderr` as a stream were `Unsupported` until `0029`, `0026` and `0025`. `process-harness`, `pipe-harness` and `stdio-harness` are the host proofs |
| `patches/0024-std-process-output-kill-reemplazo-s3.patch` | `output` kills the child when it is `TimedOut` and waits for its end, so a child that prints nothing for 60 s does not outlive the caller (issue #78, S3). The error returned is the read's, not the kill's |
| `patches/0025-std-process-parent-stdio-reemplazo-s3.patch` | this program's own `Stdout` as a child's place 1, and its `Stderr` as place 2, are the child's same place (`REQUEST_INHERIT`), so they are not refused (issue #78, S3). Other places stay `Unsupported` |
| `patches/0026-std-process-existing-pipe-reemplazo-s3.patch` | a pipe that this program already has, given as a child's stdin, stdout or stderr (`Stdio::from(PipeReader)` and the other `From<ChildPipe>` conversions) is the child's end of that pipe (issue #78, S3). Nothing is closed here: the parent keeps its end, and the kernel refuses an end of the wrong kind. `std-smoke` proves it (`STD_EXISTING_PIPE_OK`) |
| `patches/0027-std-exit-safety-reemplazo-s4.patch` | the `SAFETY:` comment that the reemplazo exit arm was missing before its call of `run_dtors` (issue #78, S4). The audit of S4 is the commit message of the change that adds it |
| `patches/0028-std-tls-keys-dynamic-reemplazo-s4.patch` | thread-local keys grow without a fixed cap (operator decision, 2026-12-31): the first 256 keep their values in the thread's TLS block, and the rest in pages mapped on demand and linked from the block's last word; the destructor list grows the same way, and a thread frees its pages after its destructors ran. `python3 thread-harness/run.py` is the host proof (`keys_past_the_fixed_table_keep_their_values_per_thread`) |
| `patches/0029-std-process-file-stdio-reemplazo-s3.patch` | a `File` as a child's stdin, stdout or stderr (`Stdio::from(File)`) goes into the map of `spawn_stdio` as its descriptor, `0x4000_0000 \| index` (issue #78, S3; operator decision, 2026-12-31). Child and parent share the kernel's open file, with one position, and the path is not opened again. The `File` stays open in the `Command`, so its next child goes on after the one before. One that is not open for what the stream does is `PermissionDenied`. `python3 process-harness/run.py` is the host proof, and `std-smoke` has the one in ring 3 (`STD_FILE_STDIO_OK`) |
| `patches/0030-std-enospc-reemplazo-s3.patch` | `ENOSPC` (-28) in `sys/io/error/reemplazo.rs` is `StorageFull` (issue #78, S3). The kernel answers it to a write that a regular file cannot hold, which was `EPERM` before, so `println!` into such a file was `BrokenPipe`. `python3 d5b-harness/run.py` and `stdio-harness` are the host proofs, and `std-smoke` has the one in ring 3 (`STD_FULL_FILE_OK`) |
| `patches/0031-std-readdir-cursor-reemplazo-s3.patch` | `read_dir` has no limit of entries (issue #78, S3; operator decision, as FreeBSD's `getdirentries`): `readdir` (15) gives the records that fit and a cursor, and `ReadDir` asks again until the kernel gives none. `0010` asked once, with room for 32, and the rest was missing without an error. The directory stays open until the end, an error or the drop of the `ReadDir`, so `remove_dir` of it is `ResourceBusy` meanwhile. An error in the middle is an item of the iterator and its last one. `python3 d5b-harness/run.py` is the host proof, and `std-smoke` lists a full volume in ring 3 |
| `patches/0032-std-paths-env-reemplazo-s4.patch` | the `target_os = "reemplazo"` arms of `sys/env` and `sys/paths` (issue #78, S4; as Unix, operator decision): variables and a current directory in the process's own memory, since the kernel has neither. A process begins without variables and in `/`. `split_paths`, `join_paths`, `temp_dir` and `home_dir` are as on Unix, but there is no list of users when `HOME` is not set. `current_exe` stays `Unsupported`. `sys/path/unix.rs` counts a path from `/` as absolute. `python3 d5b-harness/run.py` is the host proof, and `std-smoke` has the one in ring 3 (`STD_PATHS_OK`, `STD_ENV_OK`) |
| `patches/0033-std-fs-paths-reemplazo-s4.patch` | every path of `sys/fs` goes through `resolve` (issue #78, S4): relative ones from the current directory, and without `.`, `..` or a slash too many, which the kernel refuses. What comes before a `..` or a last slash must be a directory, as on Unix. It gives `canonicalize`, `metadata("/")` without opening it, and upstream's `remove_dir_all`. `read_dir` of a file is `NotADirectory`. `python3 d5b-harness/run.py` is the host proof, and `std-smoke` has the one in ring 3 (`STD_PATHS_OK`) |
| `patches/0034-std-try-clone-reemplazo-s4.patch` | `try_clone` of a `File` and of an end of a pipe (issue #78, S4). The kernel has no `dup`, so the clones share one descriptor in an `Arc`, and the last one closes it. `d5b-harness` and `pipe-harness` are the host proofs, and `std-smoke` has the one in ring 3 (`STD_CLONE_OK`) |
| `patches/0035-std-process-surroundings-stdin-reemplazo-s4.patch` | `Command` looks at what the child would begin with and not at what was asked (issue #78, S4): no variables and `/` is good, also by `env_clear`, `env_remove` or `current_dir("/")`, and the rest is `Unsupported`, also a variable or a directory that the child would inherit, which it lost in silence otherwise. A program with a slash in its path is looked for from `/`. `stdin` asks for at most 64 KiB at a time, as more is `EINVAL`. `process-harness` and `stdio-harness` are the host proofs, and `std-smoke` has the ones in ring 3 (`STD_ENV_OK`, `STD_STDIN_LONG_OK`) |
| `patches/0022-std-thread-stacks-reused-reemplazo-s3.patch` | a thread's stack is one mapping and nothing more, given back as soon as the thread is gone (issue #66). The kernel gives out released addresses again and keeps the page below every mapping unmapped, so the guard of `0016`, which was a second mapping for a moment, and its three spare stacks are gone. The kernel has no maximum of threads: `thread_create` is `EAGAIN` without memory for one more, and the stack is `ENOMEM` without memory or addresses for its mapping. A spawn that is refused either way while detached threads are there tries again up to ten times, 1 ms apart, as in `0015`. `python3 thread-harness/run.py` is the host proof |
| `patches/0023-std-args-memory-reemplazo.patch` | `Command` without a limit of 4 arguments and 160 bytes (issue #91). The kernel says when they do not fit in the child's stack, with `E2BIG` (`ArgumentListTooLong`), and starts nothing. `args` asks for the `proc_args` record with a larger buffer each time the kernel refuses one, up to 64 KiB, and reads `argc` from two bytes. `process-harness` and `d5b-harness` are the host proofs |

Patches `0001`–`0004` touch disjoint upstream files. `0005` deliberately layers
on the S0 `sys/alloc/reemplazo.rs` body introduced by `0001`; it changes no
other upstream file, so the sorted order is required. `0006` re-points the
`sys/alloc/reemplazo.rs` seam that `0005` introduced (exactly as `0005`
re-pointed what `0001` introduced), **creates** `sys/reemplazo.rs`,
`sys/time/reemplazo.rs` and `sys/thread/reemplazo.rs`, and **edits** the three
dispatch files `sys/mod.rs`, `sys/time/mod.rs` and `sys/thread/mod.rs` — the
seven-file boundary of packet `35`'s §6.2. **`0007`** (packet `41` §8.2) edits
ten upstream files: the seam `sys/reemplazo.rs`, `sys/thread/{mod,reemplazo}.rs`,
the five `sys/sync/*/mod.rs` dispatch files, and the new
`sys/sync/futex/reemplazo.rs`. Because `thread_create` (52) carries `tls` in a
**fourth** register (`r10`, the kernel's `args[3]`), `0007` owns the seam's
complete register surface — `reemplazo_syscall` → `reemplazo_syscall3` (the
third argument `futex_wait` needs, per packet `41` §8.2's "reuse, don't add a
second trampoline" rule) → `reemplazo_syscall4`, all funneling into the **one**
`int 0x80` and the **one** harness extern, now with five parameters (`a4` is
`r10`). `0008` was therefore **regenerated against the post-`0007` state** —
exactly the procedure this file forecast ("if `0007` edits the seam … `0008`
fails to apply loudly at prepare time and is regenerated against it") — and its
seam hunks moved into `0007`; `0008`'s upstream file set is now the **five**
files `sys/exit.rs`, `sys/stdio/mod.rs`, `sys/stdio/reemplazo.rs` (new),
`sys/thread_local/mod.rs` and `sys/thread_local/key/reemplazo.rs`.

The later patches also build on earlier ones, so a change to an early patch can
make a later one fail to apply:

| Patch | Edits what these created |
|---|---|
| `0009` | `sys/random/reemplazo.rs` (`0004`) |
| `0011` | `sys/alloc/reemplazo.rs` (`0001`, `0005`, `0006`) |
| `0012` | `sys/io/error/reemplazo.rs` (`0002`) |
| `0013` | `sys/fs/reemplazo.rs` (`0010`) and `sys/io/error/reemplazo.rs` |
| `0014` | `sys/sync/futex/reemplazo.rs` (`0007`) |
| `0015` | `sys/thread/reemplazo.rs` (`0006`, `0007`) |
| `0016` | `sys/thread/reemplazo.rs`, and a comment in `sys/alloc/reemplazo.rs` |
| `0018` | the arm of `sys/exit.rs` (`0008`) |
| `0020` | `sys/pipe/{mod,reemplazo}.rs` (`0019`) and `sys/stdio/reemplazo.rs` (`0008`) |
| `0021` | `sys/reemplazo.rs` (`0006`, `0007`), `sys/process/reemplazo.rs` (`0018`), `sys/pipe/{mod,reemplazo,reemplazo_wait}.rs` (`0019`, `0020`) and `sys/stdio/reemplazo.rs`; also upstream's `process.rs` |
| `0022` | `sys/thread/reemplazo.rs` (`0006`, `0007`, `0015`, `0016`), and a comment in `sys/alloc/reemplazo.rs` |
| `0023` | `sys/args/reemplazo.rs` (`0009`) and `sys/process/reemplazo.rs` (`0018`, `0021`) |
| `0024` | `sys/process/reemplazo.rs` (`0021`) |
| `0025` | `sys/process/reemplazo.rs` (`0018`, `0021`, `0024`) |
| `0029` | `sys/fs/reemplazo.rs` (`0010`, `0013`) and `sys/process/reemplazo.rs` (`0018`, `0021`, `0026`) |
| `0030` | `sys/io/error/reemplazo.rs` (`0002`, `0012`, `0013`) |
| `0031` | `sys/fs/reemplazo.rs` (`0010`, `0013`, `0029`) |
| `0033` | `sys/fs/reemplazo.rs` (`0010`, `0013`, `0029`, `0031`), over `sys/paths/reemplazo.rs` (`0032`) |
| `0034` | `sys/fs/reemplazo.rs` (and `0033`) and `sys/pipe/reemplazo.rs` (`0019` to `0021`) |
| `0035` | `sys/fs/{mod,reemplazo}.rs` (`0010`, `0033`), `sys/process/reemplazo.rs` (`0018`, `0021`, `0029`) and `sys/stdio/reemplazo.rs` (`0008`, `0020`) |

The series grows one patch per `std`-port slice; the preparer itself never
changed to accommodate it.

**Issue #2 — the key-TLS identity choice is (a), per-thread tables.** With
`0007` landed, `std::thread::spawn` aborted inside `ThreadInit::init` because
`set_current` saw the process-global `CURRENT` key already set by the parent:
the `0003` table had one value per key for the whole process. The live kernel
already publishes a per-thread FS base (`thread_create`'s `tls` argument in
`r10`, and `tls_set` (55) for the main thread), so the chosen fix extends
`0003` rather than moving to native `FS/GS` `#[thread_local]`. Option (b) is
**not usable on this target as it stands**: the JSON target has no
`thread-local-mode`, so no `PT_TLS` image is emitted, the kernel loader would
have to build the main thread's TLS image, and the std-linked entry is
`ENTRY(main)` (there is no `lang_start` TLS setup) — all of that is kernel
work this repository does not own. Option (a) keeps one mechanism (the key
table) and only changes where the values live:

- key identities (`LazyKey`, the 256 slot indices, the destructor per slot)
  stay process-global, so `thread_local!` still has one key per variable;
- the **values** live in a 2 KiB table (`KEY_TABLE_BYTES = 256 × 8`) in each
  thread's TLS block, above its stack since `0016` — the address the kernel sets as
  `IA32_FS_BASE`; `get`/`set` address it with `%fs:` (no `FSGSBASE`, which the
  Merom ISA floor forbids);
- the main thread's table is a 16-byte-aligned `.bss` static, published once
  with `tls_set` lazily on the first key access; `Thread::new` calls
  `key::thread_create_begin()` before `thread_create`, which publishes the
  parent's table first and then records the spawn so a child never takes the
  main-table path;
- `run_dtors` walks only the calling thread's table, so a child's exit cannot
  destroy the main thread's values. The thread backend asserts at compile time
  that `KEY_TABLE_BYTES <= TLS_BLOCK` (2 KiB into the 4 KiB block).

The thread harness proves the decision: `per_thread_keys_let_a_second_identity_set_current`
runs std's `set_current` check on the main thread and again inside a real
spawned host thread, and asserts the child installs its own identity while
main's survives. Before the change, the child saw main's `CURRENT` and the
check returned `Err` — the same condition that aborted `spawn`. The dtor test
also moved its value into the spawned thread, because the walk is now
per-thread by construction.

**`0004` also edits an upstream exclusion list.** Upstream's free
`hashmap_random_keys` is gated by `#[cfg(not(any(...)))]`; `0004` adds
`target_os = "reemplazo"` to that list so the free function is **not**
compiled for this target and cannot collide with the backend's exported
`hashmap_random_keys` (nor call the deliberately aborting `fill_bytes`). That
one-line addition is the only hunk outside the new module.

The generated tree is `target/stdpal/rust-src/library/`; `target/` is ignored.
Re-running the preparer replaces that whole generated tree, so local edits under
it are intentionally discarded.

## Prepare and build

From this directory:

```sh
RUST_SRC=$(./prepare-sysroot.sh)
env __CARGO_TESTS_ONLY_SRC_ROOT="$RUST_SRC" \
  cargo +nightly-2026-11-20 -Zjson-target-spec build --release \
  -Z build-std=std,panic_abort \
  -Z build-std-features=compiler-builtins-mem \
  --target targets/x86_64-reemplazo-user.json
```

The preparer prints the absolute patched `library/` path. It checks the full
rustc commit (`6905905bb7727fd0f9223f5fdc9ad4e62236d5a2`), copies the installed
`library/` tree into `target/`, and then applies **every** patch in the series,
each with its own independent property checks:

- a forward `git apply --check` against the pristine context must succeed;
- the patch is applied;
- a second forward `git apply --check` must now **fail**, detecting double
  application;
- `git apply --reverse --check` must succeed, identifying the expected patched
  state.

A source/patch context mismatch or a toolchain commit mismatch is fatal, and a
failure inside the patch stage removes the whole generated tree rather than
leaving a half-applied series behind. All script writes are below
`user/stdpal/target/stdpal/rust-src/`.

For an isolated Cargo output directory as used in the recorded S0 build, add:

```sh
CARGO_TARGET_DIR=target/stdpal/after-target
```

to the build's environment. `STD-BUILD-LOG.md` records the real before/after
commands, exit codes, and diagnostics.

## The link gate (issue #11)

Nothing else in the workspace decides whether a linked `std` image is
real. The `std-linked` example (and `std-smoke`; `std-rt` has `std-rt.ld`, with
`ENTRY(reemplazo_start)`, and the gate wants that one for it) is rooted **only** by the overlay script
`examples/std-linked.ld` (its later `ENTRY(main)` overrides the package
default `user.ld`'s `ENTRY(_start)`); a link *without* that overlay
silently produces a **1 080-byte husk with `e_entry = 0`** plus rust-lld's
`cannot find entry symbol _start` — a fail-open way to "pass" with zero
code rooted. The gate lives in exactly one place,
`link-harness/gate.py` (imported by `link-harness/run.py`, and shelled by
the xtask `smoke-user` std step through `run.py --emit`), and accepts an
image only when **all three** hold:

1. the link selected exactly `-C link-arg=-T<abs>/examples/std-linked.ld`
   — that path is the only accepted selection for this example;
2. `e_entry != 0`;
3. the image is at least 64 KiB (the real image is 125 560 B, the husk
   1 080 B, so neither side of the gap can cross the floor).

The working invocation (exactly what the gate runs, from this directory):

```sh
RUST_SRC=$(./prepare-sysroot.sh)
env __CARGO_TESTS_ONLY_SRC_ROOT="$RUST_SRC" \
  cargo +nightly-2026-11-20 -Zjson-target-spec rustc --release \
  -Z build-std=std,panic_abort -Z build-std-features=compiler-builtins-mem \
  --example std-linked --target targets/x86_64-reemplazo-user.json \
  -- -C link-arg=-T$PWD/examples/std-linked.ld
```

Run the whole gate — positive link accepted, the no-`-T` link **rejected**
(the negative test is asserted red on purpose), then the ISA scan:

```sh
python3 link-harness/run.py
```

`python3 link-harness/run.py --emit <path> [--example std-smoke]` runs
the same prepare + link + gate + ISA scan for one example and copies the
gated ELF to `<path>`; the xtask `smoke-user` std step (issue #17) uses
it and never links anything itself, so the gate stays in one place.

## How this Cargo finds the patched sources

`RUST_SRC_PATH` is **not** a `build-std` override in the pinned Cargo. This was
tested with a nonexistent value: the `core,alloc` build still exited 0 and named
the installed sysroot's `core`, `alloc`, and `compiler-builtins` paths.

The pinned Cargo source (`rust-lang/cargo` commit
`f93c676e3e7ab1aee08dc95d869700f6b99a1a20`,
`src/compiler/standard_lib.rs`, function `detect_sysroot_src_path`) first reads
`__CARGO_TESTS_ONLY_SRC_ROOT`; without it, Cargo constructs
`<sysroot>/lib/rustlib/src/rust/library`. The same source joins `Cargo.toml`
directly onto the selected path, so the environment value must name the
**`library/` directory**, not its parent.

A nonexistent `__CARGO_TESTS_ONLY_SRC_ROOT=/definitely/not/a/rust-src` fails
with exit 101 and `failed to read .../Cargo.toml`. The patched build's real log
names `target/stdpal/rust-src/library/std`, proving that the out-of-tree copy is
consumed. This variable is an internal Cargo test hook, not a stable interface;
it is valid for this pinned toolchain and must be re-checked on any Cargo bump.
The upstream source consulted is:

```text
https://github.com/rust-lang/cargo/blob/f93c676e3e7ab1aee08dc95d869700f6b99a1a20/src/compiler/standard_lib.rs
```

## `target_has_threads` probe (S0 / R6) — **retired, issue #5**

**`probe-max-threads.sh` is deleted** (2026-12-08, issue #5). Its
pre-registered §11.1 STOP premise — "the tracked target carries no
`singlethread` field to strip" — became false the moment `6541f60` removed
that field, so the probe could only ever exit 1 with that error: its
question was already answered and recorded below, and the operator's
default call was to retire it rather than repoint it. The script remains in
`git history` if a different invariant is ever wanted; nothing else in this
workspace referenced it. The measurement it produced is kept as the record.

Observed result (when the probe still ran):

```text
baseline: target_has_threads=present
max-threads=1: rejected as an unknown target-spec field
singlethread=true: target_has_threads=absent
RESULT: "singlethread": true controls target_has_threads on nightly-2026-11-20
```

Thus the plan's literal `max-threads` hypothesis is false for this rustc. The
winning field is `"singlethread": true`. An unpatched `std` build with that
field changed from eleven errors to seven: exactly the four `no_threads`
diagnostics disappeared, with no new diagnostic.

**Upstream's caveat, and this toolchain's measurement.** Upstream documents
the field as broader than a cfg switch: at
`compiler/rustc_target/src/spec/mod.rs:2139-2142` (rustc `6905905bb`) it says
the field *"affects both optimizations (e.g., atomics can be lowered to
regular operations) and is also exposed as cfg(target_has_threads)"*. On
**this** toolchain and target the optimisation half does **not** materialise:
the `target_has_atomic*` cfg sets are identical with and without the field
(checked by the now-retired `probe-max-threads.sh`, which compared the
entire cfg set
minus `target_has_threads` and failed closed on any other difference), and a
`#![no_std]` probe using `fetch_add`, `compare_exchange` and `fence` at
SeqCst compiles to identical normalised disassembly with and without it — the
`lock` prefixes survive in both. The field's only observable effect here is
the `target_has_threads` cfg. That is a measurement of *this* toolchain, not
a promise about another one, and it is one more reason the field stays
temporary staging gated on S2.

The tracked target JSON set `"singlethread": true` only for the S1
single-threaded stage. **S2 removed it** (patch `0007`'s commit): the build
now reports `target_has_threads`, the `std` build stays at 0 diagnostics,
and the cfg print shows `target_has_threads` present. That removal is what
retired the probe (issue #5): it derived its baseline by *stripping* the
field from the tracked JSON and failed closed with
`error: the tracked target carries no singlethread field to strip`
(exit 1) — packet `41` §11.1 pre-registered exactly that ("if the removal
breaks its baseline guard, that is a STOP, not an edit"), and the operator's
answer to the STOP was to delete the script instead of repointing it. Its
question and its observed result are quoted above; nothing else called it.

The allocator's compile-only state now exists only as the `0001` patch's S0
baseline: applying `0005` replaces it with one mapping per nonzero allocation,
and `0011` replaces that with two kinds. Up to 96 KiB an allocation is a block
of the arena: mappings of 32 KiB or more that are never unmapped, with one free
list in address order that merges neighbours of the same mapping, so releasing and allocating again
spends neither mappings nor addresses. Above 96 KiB it is a mapping of its own,
with `page_round(layout.size())` for both `mmap` and `munmap`; the kernel gives
out its addresses again, so the window of 1022 MiB (`mmpolicy::MAX_WINDOW_SPAN`)
limits only what is allocated at one time. No number limits the mappings of a
process (reemplazo issue #94; `alloc-harness/run.py` and `thread-harness/run.py`
fail if `mmpolicy` has `MAX_LIVE_VMAS` again). The comments in the patches `0011`,
`0016` and `0022` that speak of few mappings, or of 38, are historical: an applied
patch is not edited. Layout alignments through 4096 are served and
larger ones return null. An invalid release aborts without unwinding. `realloc`
resizes an arena block in place when the space after it allows, and otherwise
allocates, copies and releases. `std-smoke` runs it in ring 3: its cycles add
up to more than the window.

The committed D4 regression harness is deliberately **not** part of
`cargo xtask check`, because it needs the pinned nightly's generated `rust-src`.
Run its complete test and mutation gate from this directory with:

```sh
python3 alloc-harness/run.py
```

The D5a clock harness has the same shape and the same one-command gate (9
tests plus packet 35 §9.3's five mutations, each killed for its named
witness):

```sh
python3 clock-harness/run.py
```

The D6 thread harness (packet 41 §8.5) proves the thread/futex/TLS
backends over a fake kernel that models syscalls 31, 32, 52–57 and 93 — real host threads
behind `thread_create`, join-once semantics, the futex fast path,
deadlines, the no-progress rule, and the per-thread `set_current` spawn
proof (issue #2: a second identity is accepted, main's survives), threads that nobody joins, many threads at once, and the guard below each stack — 27
tests, with its fifteen mutations (the
trampoline's destructor walk, `futex_wake`, `futex_wait`'s expected value,
`futex_wait`'s relative timeout, join-before-exit, `thread_create`'s tid, the reap-once check, five of the detach path, and three of the stack and its guard):

```sh
python3 thread-harness/run.py
```

The runner prepares the source, writes current cap constants under `target/`,
compiles the exact generated `sys/alloc/reemplazo.rs` with
`--cfg reemplazo_harness`, `--check-cfg=cfg(reemplazo_harness)`, and
`--check-cfg=cfg(test)`, runs 26 tests, and then proves that every PAL mutation
fails. It restores the generated PAL after the sweep. The `std` build
uses the same cfg declaration through command-line `RUSTFLAGS`, never through
`.cargo/config.toml` or an upstream lint allowance.
