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

**Current count: 0** (a `std`-linked binary compiles and links). The clock
backends (**D5a**, patch `0006`) are in. Remaining gates before a `std`-linked
binary *runs* in ring 3: threads/TLS/rt (**D6 + UAL-8**), entropy (**D5b**) —
see `docs/std-port-plan.md` and the stage table in
`docs/agent-briefs/README.md`.

**Hash methods:** every digest quoted in the historical log is re-derivable
from the vendored `rust-src` under `user/stdpal/target/stdpal/` (regenerable by
the S0 preparer; see `PATCHING.md`). The historical narratives (BEFORE/AFTER
diff tables, per-stage analysis) live in this file's git history.
