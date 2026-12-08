//! Opt-in link fixture for upstream `std`, patched for Reemplazo.
//!
//! Build this example explicitly with `-Z build-std=std,panic_abort`. It is not
//! part of the default `core,alloc` fixture build. The S0 allocator still
//! returns null, so executing the allocation-using body is not a runtime proof.
#![feature(restricted_std)]
#![no_main]

use std::collections::HashMap;
use std::fmt::Write as _;
use std::string::String;
use std::vec::Vec;

thread_local! {
    static TLS_DTOR: std::cell::RefCell<Vec<u8>> = std::cell::RefCell::new(Vec::new());
}

/// Called directly by the fixture-specific `ENTRY(main)` linker command.
#[unsafe(no_mangle)]
pub extern "C" fn main() -> ! {
    let mut values = Vec::new();
    values.extend_from_slice(&[3_u32, 5, 8, 13]);

    let mut report = String::new();
    for value in &values {
        if write!(&mut report, "{value},").is_err() {
            exit(3);
        }
    }

    let sum = values.iter().copied().sum::<u32>();
    let mut sums = HashMap::new();
    sums.insert("sum", sum);
    let selected = sums.get("sum").copied().unwrap_or(0);
    let rendered = format!("{report}{selected}");

    // The stdio seam (patch 0008): `print!`/`eprintln!` reach the console
    // through `sys::stdio::reemplazo` and the three-register syscall seam.
    // A ring-3 run of these lines is the battery's proof; the compile/link
    // gate is this fixture's.
    println!("std-linked stdout {rendered}");
    eprintln!("std-linked stderr {rendered}");

    // Registers the `thread_local!` destructor path (patch 0008's
    // `run_dtors` walks it at exit through `sys::exit`'s reemplazo arm).
    TLS_DTOR.with(|slot| slot.borrow_mut().push(7));

    exit(if rendered == "3,5,8,13,29" { 0 } else { 1 })
}

/// The real `std` exit path: `std::process::exit` → `sys::exit::exit`'s
/// reemplazo arm (TLS-destructor walk, then kernel exit syscall 1).
fn exit(code: i32) -> ! {
    std::process::exit(code)
}
