//! DRIVERS.ELF: the devices of this computer and their drivers.

#![no_std]
#![no_main]
#![deny(unsafe_op_in_unsafe_fn)]

use user_drivers::Drivers;

#[cfg(target_os = "none")]
core::arch::global_asm!(include_str!("../start.S"), options(att_syntax));

#[unsafe(no_mangle)]
pub extern "C" fn main() -> ! {
    user_app::run(Drivers::read())
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    user_app::panicked("user-drivers", info)
}
