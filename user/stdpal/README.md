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

## 3. Proven vs not proven

**Proven:** the pinned nightly + rust-src installation; the custom-target cfg;
source compilation of upstream `core`/`alloc`/`std` (diagnostic count **0**,
`STD-BUILD-LOG.md`); a fixed static `ET_EXEC` satisfying the load-layout
invariants; no post-v1 (SSE4+/AVX) mnemonics in the linked image
(`user/stdpal/scan_isa.py`, two-argument form).

**Not proven:** any *execution* of a `std`-linked binary in ring 3 (D5a +
UAL-7 and D6 + UAL-8 have landed; what remains is D5b's capability set and
the `rt` startup contract), real hardware, GPUI compatibility, or the root
workspace's QEMU smoke chains.

## 4. Remaining work for a *running* official `std`

The full area table (PAL dispatch, allocation, stdio, args/env, threads, TLS,
futex, time, filesystem, random, process/rt, runtime acceptance) lives in the
git history of this file and is carried forward by
`docs/std-port-plan.md` + the D-stage packets (`35-…`, `41-…` in
`docs/agent-briefs/`). Short form:

1. **D5a + UAL-7** — clocks (42–44): the `sys/time` / `sys/thread` backends
   and the shared syscall seam landed as patch `0006`
   (`Instant`/`SystemTime`/chunked `sleep`); what remains is the ring-3
   pacing proof (the operator's `desktoptest` lane).
2. **D6 + UAL-8** — threads, TLS base publication, futex (52–57): the `std`
   backends landed as patch `0007` (`Thread`/join/trampoline over 52–54,
   the futex over 56/57, `Mutex`/`Condvar`/`RwLock`/`Once`/`Parker`
   selecting the shared futex modules) and the temporary `singlethread`
   probe flag is **removed** — the target now reports `target_has_threads`
   and the `std` build stays at 0 diagnostics. D-33: the model is
   **preemptive**. The key-TLS identity question is settled (issue #2,
   option (a): per-thread value tables at each thread's `IA32_FS_BASE`, with
   the main table published by `tls_set` 55), proved by the thread
   harness's `set_current` spawn test. What remains: the ring-3 two-thread
   proof in the operator's `smoke-user` lane.
3. **D5b** — random/entropy (45), fs seek/truncate/unlink/rename (46–49),
   proc_args (50), mem_map_aligned (51).
4. **D7 / UAL-9** — spawn_path / wait_any / pipes (58–60).
5. Runtime acceptance — a ring-3 `std` lane asserting only what actually runs.

## 5. Stage history (one line each)

| Stage | What | Commit |
|---|---|---|
| S0 | pinned nightly + reproducible substrate + the honest upstream probe (exit 101, 4+7 errors) | `c794430` |
| S0 hardening (A2) | preparer ordering, cargo pin, symlink guard, probe anchor | `48182da` + `18bbaf9` |
| D2 | `sys/io/error/reemplazo` (4 → 1) | `60c175b` |
| D3 | `sys/thread_local/key/reemplazo` (1 → 2) | `998249c` |
| D3b | `sys/random/reemplazo` + first `std` link (2 → 0); scanner fail-closed fix | `7a5628d` + `f117668` |
| D4 | mapping-backed `GlobalAlloc` (0 → 0) | `ab6869b` + `b30ae5b` |
