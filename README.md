# userland

Ring-3 tenants of the [reemplazo](https://github.com/LuisErnestoZamb/reemplazo) OS.

This repository holds the userspace: `userlib` (the syscall ABI mirror) and
the ring-3 crates under `user/` (the `hello` canary plus the tab shell,
desktop, editor, gpui, git, logger, net, shell, stdhello and stdpal).

`user/desktop` shows each program in a tab, with a process of its own. Such a
program is an ELF in the program store (`/APPS/<NAME>.ELF`) that implements
`App` of `user/app` and calls `run`: `user/drivers` is `DRIVERS.ELF`, and
`user/testapp` is `TESTAPP.ELF`, which only the test lanes carry.

## Build

The crates target `x86_64-unknown-none` (x86-64-v1, no SSE4+). The same
toolchain and flags as the kernel repo apply; never build with
`-C target-cpu=native`.

```sh
# the hello canary (root workspace member)
cargo build -p user-hello --release --target x86_64-unknown-none

# a standalone tenant (its own workspace + target dir)
cargo build --manifest-path user/desktop/Cargo.toml --release --target x86_64-unknown-none
```

The kernel repo consumes these crates via its vendor-sync path (`cargo xtask
vendor-sync`) and stages the resulting ELFs as boot modules.
