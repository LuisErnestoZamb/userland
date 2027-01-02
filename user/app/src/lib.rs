//! What a program needs to be a tab of the desktop.
//!
//! A program is an ELF of its own in the program store. `user/desktop`, the
//! shell, starts one process per tab, says where its window goes, and sends it
//! the keys while its tab is the active one. A program implements [`App`] and
//! calls [`run`]; the window, the messages and the idle wait are done here.
//!
//! The shell uses the same crate for the other end: [`protocol`] is the only
//! definition of the messages, and [`Pane`] the only owner of a window.

#![cfg_attr(not(test), no_std)]
// The only unsafe blocks are the mapped-surface slice in `Pane::paint` and the
// reads of the argv block in `runtime`, each with a scoped allow and a proof.
#![deny(unsafe_code)]
#![deny(unsafe_op_in_unsafe_fn)]

pub mod clipboard;
pub mod edit;
mod pane;
pub mod protocol;
mod runtime;
mod text;

pub use pane::Pane;
pub use runtime::{App, panicked, run};
pub use text::Text;
