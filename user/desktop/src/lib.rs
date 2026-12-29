//! The desktop's shell without the machine: which tabs there are, what a key or
//! a click does, and the messages with the programs in the tabs. The system
//! calls are behind [`shell::System`], so all of it is tested on the host; the
//! binary adds the screen and the input.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod lang;
pub mod launcher;
pub mod notice;
pub mod pace;
pub mod permission;
pub mod pointer;
pub mod programs;
pub mod settings;
pub mod shell;
pub mod steps;
pub mod system_menu;
pub mod tabs;
pub mod view;
