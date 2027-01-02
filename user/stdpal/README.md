# `stdpal`: pinned-nightly `build-std` groundwork

This standalone workspace proves that this repository can compile **Rust's own
`core`, `alloc` and `std` sources** for the Reemplazo user target. It is not a
member of the root workspace; the root toolchain is unchanged. The successful
artifact is `target/x86_64-reemplazo-user/release/stdpal`. The build history
and the diagnostic-count invariant live in `STD-BUILD-LOG.md`.

## 1. Toolchain pin

`rust-toolchain.toml` pins the dated nightly (installed with
`rustup toolchain install nightly-2026-11-20 --profile minimal
--component rust-src,llvm-tools`):

```text
nightly-2026-11-20
rustc 1.102.0-nightly (6905905bb 2026-11-19)
commit 6905905bb7727fd0f9223f5fdc9ad4e62236d5a2
LLVM 23.1.6
```

Nightly is required for `-Z build-std`; `RUSTC_BOOTSTRAP=1` is **not** used.
`rust-src` supplies upstream's real library sources; `llvm-tools` supplies
`rust-lld` and the ELF tools.

## 2. Building

```sh
cd user/stdpal
cargo -Zjson-target-spec build --release \
  -Z build-std=std,panic_abort \
  -Z build-std-features=compiler-builtins-mem \
  --target targets/x86_64-reemplazo-user.json
```

Load-bearing facts (do not remove):

- `targets/x86_64-reemplazo-user.json` uses `json-target-spec = true` and
  target rustflags `-C target-cpu=x86-64 -C relocation-model=static
  -C code-model=large`.
- The fixture's linker script needs **`ENTRY(main)`** — with `ENTRY(_start)`
  the linker GC'd nearly everything and emitted "cannot find entry symbol
  _start".
- The patched `rust-src` lives under `target/stdpal/` and is **regenerable**
  by the S0 preparer (see `PATCHING.md`); editing the installed toolchain in
  place is not a reproducible port (D-23's seam rule applies to the patched
  tree).
- **No SSE in ring 3 (for now):** the target's `features` disable
  `mmx/sse/sse2`. The kernel never sets `CR4.OSFXSR` (its own
  `x86_64-unknown-none` spec leaves SSE off — see the root
  `.cargo/config.toml` note that SSE-for-userland belongs to a later
  milestone), so any ring-3 SSE instruction faults with `#UD`. The
  previous `+mmx,+sse,+sse2` spelling killed the std consumer at its
  first `movups` (issue #17: `FATAL: exception 6 … rip=0x800000887e`).
  Re-enabling requires the kernel milestone (OSFXSR **and** XMM
  save/restore in the ISR stubs) — never just the flag.
- The single syscall seam is `library/std/src/sys/reemplazo.rs` (**D-23**).

An ordinary program, with a `fn main` and no `#![no_main]`, links with
`examples/std-rt.ld` in place of `examples/std-linked.ld`. Its entry is
`reemplazo_start`, in `std` itself (patch `0017`), and it goes through
`lang_start`. It still needs `#![feature(restricted_std)]`.

## 3. Running the proofs

| Command, from the kernel checkout next to this one | Machine | What it runs |
|---|---|---|
| `cargo xtask stdharness` | the Mac; no VM, no Docker | `stdsrc`, then the eight harnesses below, about 3 minutes |
| `cargo xtask stdsrc` | the Mac | only the preparer, twice, with the same digest both times |
| `cargo xtask smoke-user` | the lanes VM (Docker and QEMU) | `examples/std-smoke.rs` in ring 3, which starts `examples/std-rt.rs` |

`stdharness` needs `python3`, `git` and the pinned nightly. It runs every step
even after a failure, prints one `PASS` or `FAIL` line per step, and ends with
`STDHARNESS_OK steps=9` and status 0, or `STDHARNESS_FAILED` and status 1. A
`*-harness` directory it does not know is a failure too. `cargo xtask check`
does not run it, because of the time it takes: run it after any change in this
directory or in the kernel constants that the harnesses read.

| Step | What it proves | Success line |
|---|---|---|
| `stdsrc` | the patched `rust-src` is reproducible | `STDSRC_REPRO_OK digest=…` |
| `link` | the std examples link; the gate refuses the empty image; `std-rt` starts at `std`'s own entry; no instruction after x86-64-v1 | `LINK_HARNESS_OK … husk=reject runtime=ok isa=ok` |
| `alloc` | the allocator | `ALLOC_HARNESS_OK tests=26 mutations=15 survivors=0` |
| `stdio` | stdin, stdout, stderr and the TLS destructor walk | `STDIO_HARNESS_OK tests=16 mutations=10 survivors=0` |
| `clock` | `Instant`, `SystemTime` and `sleep` | `CLOCK_HARNESS_OK tests=9 mutations=5 survivors=0` |
| `d5b` | entropy, arguments, files, paths, the current directory, variables and error kinds | `D5B_HARNESS_OK tests=34` |
| `thread` | threads, their stack guard, futex and per-thread TLS keys | `THREAD_HARNESS_OK tests=28 mutations=16 survivors=0` |
| `process` | `Command`: arguments, exit status, `wait`, `kill`, piped and null streams, `output`, and what it refuses | `PROCESS_HARNESS_OK tests=27 mutations=15 survivors=0` |
| `pipe` | `io::pipe`, and the standard streams over a pipe: order, waiting and its limit, two pipes read at once, the end, clones and `BrokenPipe` | `PIPE_HARNESS_OK tests=18 mutations=13 survivors=0` |

To run one alone, from this directory: `python3 <step>-harness/run.py`. It
reads the kernel's constants from `../../../reemplazo`, or from
`REEMPLAZO_KERNEL_REPO` if that is set. Its logs are in
`target/<step>-harness/`. Do not run two at once: they share the generated tree.

The harnesses compile the real backends for the Mac against a fake kernel. Only
`smoke-user` executes `std` in ring 3. After the kernel's own markers it expects,
in this order:

```text
STD_LINKED_FORMAT_OK  STD_LINKED_ALLOC_OK   STD_LINKED_FS_OK
STD_LINKED_THREAD_OK  STD_LINKED_TIME_OK    STD_ALLOC_ARENA_OK
STD_ALLOC_PIECES_OK   STD_STDERR_OK         STD_HASHMAP_OK
STD_STDIN_WAITING     STD_STDIN_OK          STD_ARGS_OK
STD_SYNC_OK           STD_BARRIER_OK        STD_RT_OK
STD_PROCESS_OK        STD_PIPE_OK           STD_PIPE_FULL_OK
STD_OUTPUT_OK         STD_EXISTING_PIPE_OK  STD_FILE_STDIO_OK
STD_FULL_FILE_OK      STD_FULL_OPEN_OK      STD_PATHS_OK
STD_ENV_OK            STD_CLONE_OK          STD_STDIN_LONG_OK
STD_ARGS_MANY_OK      STD_LINKED_EXIT_OK    USER_RETURN_OK
```

A failed check prints `STD_SMOKE_FAIL: <case>`, and the lane fails. The
`USER_FAULT` before `STD_SYNC_OK` is expected: it is a second process that
overflows a stack on purpose. So are the ones before `STD_RT_OK` and
`STD_PROCESS_OK`: a `main` that panics. The one before `STD_OUTPUT_OK` is a
`println!` without a reader, and the one before `STD_FULL_FILE_OK` a `println!`
into a full file.

## 4. Status

`std` runs in ring 3 under QEMU: the `smoke-user` lane passed on the lanes VM
with all the markers above (reemplazo issue #78, S2). Not proven, or missing:

- any run on real hardware;
- upstream's `rt` startup, `std::process` with `output`, `io::pipe` and
  `println!` into a full pipe in ring 3: the examples link, but the lane has not
  run since they were added;
- that the arena's cycles cross the whole address window in ring 3: `std-smoke`
  does it before `STD_ALLOC_ARENA_OK`, but the lane has not run since the cycles
  were raised for the window of 1022 MiB;
- a program with more than four arguments in ring 3: `std-smoke` does it before
  `STD_ARGS_MANY_OK`, but the lane has not run since that was added. The
  arguments are in the child's stack and take at most a quarter of it, 16 KiB;
  more is `ArgumentListTooLong`;
- `std::env::args` asks for a record of at most 64 KiB (`RECORD_CAPS`); with a
  larger one it gives no arguments (accepted by the operator, 2026-12-31);
- `Barrier` in ring 3: `std-smoke` does it before `STD_BARRIER_OK`, but the lane
  has not run since that was added;
- file times, `sync_all` and `env::current_exe`, which are `Unsupported`;
- the current directory, relative paths, `canonicalize`, `remove_dir_all`, variables
  and `try_clone` in ring 3 (`0032` to `0035`): `std-smoke` does them before
  `STD_PATHS_OK`, `STD_ENV_OK`, `STD_CLONE_OK` and `STD_STDIN_LONG_OK`, but the lane
  has not run since they were added. The kernel knows neither the current directory
  nor the variables. They are of one process: it begins in `/` and without variables;
- a clone of a `File` or of an end of a pipe is the same descriptor of the kernel,
  which closes with the last clone (`0034`). One open file has one position, as after
  `dup` on Unix;
- a `File` as a child's stream in ring 3: `std-smoke` does it before
  `STD_FILE_STDIO_OK`, but the lane has not run since that was added. The same for
  a write and a `println!` into a file that can hold no more, which is
  `StorageFull` (`0030`, `STD_FULL_FILE_OK`), and for a new file in a volume that
  has no place for it, which is `StorageFull` too (`STD_FULL_OPEN_OK`);
- a `read_dir` of more entries than one call gives in ring 3 (`0031`): `std-smoke`
  lists a full volume before `STD_FULL_OPEN_OK`, but the lane has not run since that
  was added;
- a child that would begin with a variable or outside `/`, also when it would only
  inherit that from this program: `env_clear`, `env_remove` and `current_dir("/")`
  make such a `Command` good (`0035`). The same for this program's own
  `Stdout` or `Stderr` in another place than its own (`Stdout` is place 1,
  `Stderr` place 2): these are `Unsupported`. `process::id` panics, because no system call gives it;
- a read or a write that waits for a pipe for more than 60 s: it is `TimedOut`,
  also when the other end is only slow. So `output` of a child that
  prints nothing for that long is an error, and the child is killed (`0022`);
- thread-local keys grow without a fixed cap (operator decision, 2026-12-31):
  the first 256 keep their values in each thread's TLS block, the rest in pages
  mapped on demand, linked from the block's last word. A thread frees its pages
  after its destructors run; keys are never reused. A key whose page cannot be
  mapped aborts the process with `out of memory for TLS keys` (`0028`);
- a thread's destructors run in at most 5 rounds (`MAX_DTOR_ROUNDS`): a value a
  destructor sets again after the last round is not destroyed. This is a guard so
  that the thread ends, not a capacity (accepted by the operator, 2026-12-31);
- `std::net`, which has no backend here;
- many allocations over 96 KiB, or threads, at one time: each takes a mapping of
  its own. No number limits the mappings of a process or its threads, only the
  memory that is free and the window of addresses (reemplazo issue #94). In ring 3 the eight threads at once of `std-smoke` and its
  mapped blocks in the same place have not run yet.

The open work is in issue #78.

## 5. Stage history (one line each)

| Stage | What | Commit |
|---|---|---|
| S0 | pinned nightly + reproducible substrate + the honest upstream probe (exit 101, 4+7 errors) | `c794430` |
| S0 hardening (A2) | preparer ordering, cargo pin, symlink guard, probe anchor | `48182da` + `18bbaf9` |
| D2 | `sys/io/error/reemplazo` (4 → 1) | `60c175b` |
| D3 | `sys/thread_local/key/reemplazo` (1 → 2) | `998249c` |
| D3b | `sys/random/reemplazo` + first `std` link (2 → 0); scanner fail-closed fix | `7a5628d` + `f117668` |
| D4 | mapping-backed `GlobalAlloc` (0 → 0) | `ab6869b` + `b30ae5b` |
