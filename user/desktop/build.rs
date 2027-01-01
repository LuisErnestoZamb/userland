//! Link args for the M2 ring-3 desktop ELF (same contract as user/shell).
//!
//! The script is **target-gated**: this package is also a host-tested library
//! (`cargo test --lib` and `xtask`'s dev-dependency), and the ring-3 link
//! contract (`-T user.ld`, `-z max-page-size`) is only valid for
//! `x86_64-unknown-none` — the macOS host linker rejects it.

fn main() {
    println!("cargo:rerun-if-changed=user.ld");
    println!("cargo:rerun-if-changed=start.S");
    if std::env::var("TARGET").as_deref() != Ok("x86_64-unknown-none") {
        return;
    }
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR set by cargo");
    println!("cargo:rustc-link-arg=-T{manifest}/user.ld");
    println!("cargo:rustc-link-arg=-z");
    println!("cargo:rustc-link-arg=max-page-size=0x1000");
}
