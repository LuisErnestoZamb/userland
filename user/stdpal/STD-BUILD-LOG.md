# S0 `build-std=std` diagnostics — the invariant and the counts

**The invariant: the diagnostic count goes DOWN, never sideways or up.**
Every `std`-port slice that touches the patched `rust-src` re-runs the probe
below and records the count here. The full per-stage narratives are in the git
history of this file.

```
cd user/stdpal
cargo -Zjson-target-spec build --release \
  -Z build-std=std,panic_abort \
  -Z build-std-features=compiler-builtins-mem \
  --target targets/x86_64-reemplazo-user.json
```

| Stage | Count before → after | What closed the errors | Commit |
|---|---|---|---|
| S0 (unpatched baseline) | — → **4** | none — the four `cfg_select`/sync fallback errors define the port's integration points | `c794430` |
| D2 (I/O-error PAL) | 4 → **1** | `sys/io/error/reemplazo` | `60c175b` |
| D3 (TLS key backend) | 1 → **2** | the TLS error cleared; two random errors revealed | `998249c` |
| D3b (random backend) | 2 → **0** | `sys/random/reemplazo`; **the first `std` link** | `7a5628d` + `f117668` |
| D4 (mapping allocator) | 0 → **0** | `sys/alloc/reemplazo` over mapped pages | `ab6869b` + `b30ae5b` |
| D5a (clocks, std half) | 0 → **0** | `sys/time/reemplazo` + `sys/thread/reemplazo` over clock syscalls 42–44, shared seam `sys/reemplazo.rs` (patch `0006`) | `c4b0e9e` |
| S1 (stdio + TLS destructor path) | 0 → **0** | `sys/stdio/reemplazo` + the seam's `reemplazo_syscall3`, the `run_dtors` walk and `sys/exit`'s arm (patch `0008`); proved by `stdio-harness/` (13 tests, 8 mutations) | — |
| D6 + UAL-8 (threads/futex/sync, `singlethread` removed) | 0 → **0** | `sys/thread/reemplazo` (52–54) + `sys/sync/futex/reemplazo` (56/57) + the five sync dispatch arms + the seam's `reemplazo_syscall4` (patch `0007`), **with the `singlethread` flag gone from the target JSON** — the removal is what makes the sync `no_threads` fallbacks and the `os` TLS arm compile; proved by `thread-harness/` (14 tests, 6 mutations) | — |
| Issue #2 (per-thread key-TLS) | 0 → **0** | patch `0003`'s key backend now keeps one value table per thread at the kernel-published `IA32_FS_BASE` (main table published with `tls_set` 55), and `0007`'s `Thread::new` zeroes the block and calls `key::thread_create_begin`; `0008`'s `run_dtors` walks only the calling thread's table. Proved by `thread-harness/`'s `per_thread_keys_let_a_second_identity_set_current` (15 tests, 6 mutations) | — |
| S1 (entropy, args, fs) | 0 → **0** | patches `0009` and `0010`; proved by `d5b-harness/` and in ring 3 | `108beaa` |
| S1 (arena allocator) | 0 → **0** | patch `0011`; proved by `alloc-harness/` and in ring 3 | `5925069` |
| S1 (error kinds, directories, `create_new`) | 0 → **0** | patches `0012` and `0013`; proved by `d5b-harness/`, and the directories and `create_new` in ring 3 | `17f032a` + `a58ecb3` |
| S2 (futex timeout, detach, stack guard) | 0 → **0** | patches `0014`, `0015` and `0016`; proved by `thread-harness/` and in ring 3 | `038016d` + `21d6cba` + `731b0af` |
| S3 (runtime start) | 0 → **0** | patch `0017`; linked by `link-harness/`, and run by `std-smoke` | — |
| S3 (processes) | 0 → **0** | patch `0018`; proved by `process-harness/`, and run by `std-smoke` | — |
| S3 (pipes) | 0 → **0** | patch `0019`; proved by `pipe-harness/`, and run by `std-smoke` | — |
| S3 (streams over a pipe) | 0 → **0** | patch `0020`; proved by `pipe-harness/`, and run by `std-smoke` | — |
| S3 (`output` kills a silent child) | 0 → **0** | patch `0022`; proved by `process-harness/`, `a_silent_child_is_not_killed` mutation |
| S3 (`output` and piped streams) | 0 → **0** | patch `0021`; proved by `process-harness/`, `pipe-harness/` and `stdio-harness/`, and run by `std-smoke` | — |
| Arguments without a count (issue #91) | 0 → **0** | patch `0022`; proved by `process-harness/` and `d5b-harness/`, and run by `std-smoke` | — |

The test counts in a row are those of its commit. Today's are in `README.md`,
section 3: 25 tests and 14 mutations for `thread-harness/`, for example.

**Current count: 0**, with `target_has_threads` present. A `std`-linked binary
also runs in ring 3: `cargo xtask smoke-user` boots `examples/std-smoke.rs` in
QEMU, up to `STD_LINKED_EXIT_OK`. `std-smoke` enters at `main`; `std-rt`
has an ordinary `fn main` and enters through upstream's `rt` startup. `README.md`, section 4, lists what else is not
proven.

**Hash methods:** every digest quoted in the historical log is re-derivable
from the vendored `rust-src` under `user/stdpal/target/stdpal/` (regenerable by
the S0 preparer; see `PATCHING.md`). The historical narratives (BEFORE/AFTER
diff tables, per-stage analysis) live in this file's git history.
