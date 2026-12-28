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
| S1 (entropy, args, fs) | 0 → **0** | patches `0009` and `0010`; proved on the host by `d5b-harness/` (10 tests) and the link gate. The ring-3 run is pending | — |

**Current count: 0** (a `std`-linked binary compiles and links, **with
`target_has_threads` present** — the `singlethread` staging flag was removed
in the D6 commit). The clock backends (**D5a**, patch `0006`), the stdio +
TLS-destructor halves (patch `0008`) and the thread/futex/sync backends
(patch `0007`) are in — `print!`/`eprintln!`, `thread_local!` destructors
(including the spawned-thread walk), `Mutex`/`Condvar`/`RwLock`/`Once`/
`Parker` and `std::thread`'s backend all have real implementations.
Remaining gates before a `std`-linked binary is verified in ring 3: the `rt`
startup contract and the ring-3 lane proof itself —
see `docs/std-port-plan.md` and the stage table in
`docs/agent-briefs/README.md`. The key-TLS identity question is settled by
issue #2 (option (a), per-thread tables; see `PATCHING.md`): a spawned
thread's `CURRENT`/`ID` are its own, so `ThreadInit::init`'s `set_current`
accepts the second identity. Ring-3 execution of the two-thread proof
remains the operator's `smoke-user` lane.

**Hash methods:** every digest quoted in the historical log is re-derivable
from the vendored `rust-src` under `user/stdpal/target/stdpal/` (regenerable by
the S0 preparer; see `PATCHING.md`). The historical narratives (BEFORE/AFTER
diff tables, per-stage analysis) live in this file's git history.
