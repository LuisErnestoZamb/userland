//! Link args for the first userland ELF. Absolute paths so the build works
//! from any working directory (same pattern as `kernel/build.rs`).
//!
//! The script is **target-gated** (same pattern as `user/desktop` and
//! `user/tabshell`): the ring-3 link contract (`-T user.ld`,
//! `-z max-page-size`) is only valid for `x86_64-unknown-none` — the macOS
//! host linker rejects those flags (`ld: unknown options: -z -T`).

fn main() {
    println!("cargo:rerun-if-changed=user.ld");
    println!("cargo:rerun-if-changed=start.S");
    if std::env::var("TARGET").as_deref() != Ok("x86_64-unknown-none") {
        return;
    }
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR set by cargo");
    // Code model comes from the workspace `.cargo/config.toml`
    // (`[target.x86_64-unknown-none]` carries `-C code-model=large`): every
    // unit in this workspace is ring-3 code linked at USER_BASE, and the
    // kernel repo's `xtask` passes the same flag set via RUSTFLAGS env.
    println!("cargo:rustc-link-arg=-T{manifest}/user.ld");
    // 4 KiB is the x86-64 base page size and matches the kernel's own
    // linker build arg. Every PT_LOAD then has p_vaddr % 4096 == p_offset
    // % 4096, so the ELF loader can map with a flat file→frame copy plus a
    // zero-fill of p_filesz..p_memsz.
    println!("cargo:rustc-link-arg=-z");
    println!("cargo:rustc-link-arg=max-page-size=0x1000");
}
