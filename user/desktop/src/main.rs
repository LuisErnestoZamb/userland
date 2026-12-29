//! The desktop: a strip of tabs, each with a program of its own process.
//!
//! This binary is the screen and the input around [`user_desktop::shell`]. It
//! owns the console, the keyboard and the pointer, and two windows: the
//! desktop, which covers the panel and is below everything, and the menu,
//! which exists only while it is open and is created last, above the program.
//! The menu's surface stays for the next time.

#![no_std]
#![no_main]
#![deny(unsafe_op_in_unsafe_fn)]

use user_app::{Pane, Text};
use user_desktop::pace::{MenuSurface, Turns};
use user_desktop::shell::{MenuKind, Shell, System, Target};
use user_desktop::view;
use user_gpui::tab_strip::Hit;
use user_gpui::{Pixels, Size, px};
use userlib as sys;

#[cfg(target_os = "none")]
core::arch::global_asm!(include_str!("../start.S"), options(att_syntax));

/// Where the language is saved. Only the desktop may use a file here.
const LANGUAGE_FILE: &[u8] = b"/LANGUAGE";

/// The largest surface the kernel gives one process.
const MAX_WIDTH: i64 = 1280;
const MAX_HEIGHT: i64 = 800;
/// How long to wait for input before the programs get their turn.
const INPUT_WAIT_MS: u64 = 10;

/// The kernel, and the menu's window.
struct Machine {
    menu: Option<Pane>,
    menu_surface: MenuSurface,
}

impl Machine {
    fn drop_menu(&mut self) {
        self.menu = None;
        self.menu_surface.lost();
    }
}

impl System for Machine {
    fn app_list(&mut self, out: &mut [u8]) -> i64 {
        sys::app_list(out)
    }

    fn spawn_path(&mut self, path: &[u8], argv: &[u8]) -> i64 {
        sys::spawn_path(path, argv)
    }

    fn fs_grant(&mut self, pid: u32, root: &[u8]) -> i64 {
        sys::fs_grant(pid, root)
    }

    fn has_folder(&mut self, path: &[u8]) -> bool {
        let fd = sys::fs_open(path, sys::O_RDONLY);
        if fd < 0 {
            return false;
        }
        let mut stat = [0; sys::STAT_LEN];
        let known = sys::fs_stat(fd, &mut stat) == sys::STAT_LEN as i64;
        let _ = sys::fs_close(fd);
        known && stat[8] == sys::KIND_DIR
    }

    fn waitpid(&mut self, pid: u32) -> i64 {
        sys::waitpid(pid, 0)
    }

    fn kill(&mut self, pid: u32) -> i64 {
        sys::kill(pid)
    }

    fn send(&mut self, pid: u32, message: &[u8]) -> i64 {
        sys::ipc_send(sys::ipc_handle(pid), message)
    }

    fn receive(&mut self, out: &mut [u8]) -> i64 {
        sys::ipc_recv(out)
    }

    fn driver_info(&mut self, out: &mut [u8]) -> i64 {
        let mut count = 0;
        sys::driver_info(out, &mut count)
    }

    fn steplog_read(&mut self, out: &mut [u8]) -> i64 {
        sys::steplog_read(out)
    }

    fn driver_retry(&mut self) -> i64 {
        sys::driver_retry()
    }

    fn power_off(&mut self) -> i64 {
        sys::power_off()
    }

    fn sshd_state(&mut self, op: u64) -> i64 {
        sys::sshd_state(op)
    }

    fn kernel_log_read(&mut self, seq: u64, out: &mut [u8]) -> i64 {
        sys::kernel_log_read(seq, out)
    }

    fn load_language(&mut self, out: &mut [u8]) -> i64 {
        let fd = sys::fs_open(LANGUAGE_FILE, sys::O_RDONLY);
        if fd < 0 {
            return fd;
        }
        let read = sys::fs_read(fd, out);
        let _ = sys::fs_close(fd);
        read
    }

    /// The kernel answers the close once the file is on the disk. Without a disk
    /// for the files it keeps them until the computer is turned off.
    fn save_language(&mut self, code: &[u8]) -> i64 {
        let flags = sys::O_WRONLY | sys::O_CREAT | sys::O_TRUNC;
        let fd = sys::fs_open(LANGUAGE_FILE, flags);
        if fd < 0 {
            return fd;
        }
        let written = sys::fs_write(fd, code);
        let closed = sys::fs_close(fd);
        if written < 0 { written } else { closed }
    }

    fn time(&mut self) -> i64 {
        sys::time()
    }

    fn print(&mut self, line: &str) {
        sys::write_str(line);
    }

    fn close_menu(&mut self) {
        // Without its surface the kernel removes the window too.
        if self.menu.as_mut().is_some_and(|menu| menu.hide().is_err()) {
            self.drop_menu();
        }
    }
}

/// Where the pointer is. The kernel sends relative movements, and both ends
/// stop at the panel's edges.
struct Pointer {
    x: i32,
    y: i32,
    pressed: bool,
}

impl Pointer {
    /// Apply one record; true when the left button went down.
    fn apply(&mut self, size: Size<Pixels>, dx: i32, dy: i32, buttons: u32) -> bool {
        self.x = self.x.saturating_add(dx).clamp(0, size.width.0 - 1);
        self.y = self.y.saturating_add(dy).clamp(0, size.height.0 - 1);
        let was_pressed = core::mem::replace(&mut self.pressed, buttons & 1 != 0);
        self.pressed && !was_pressed
    }
}

fn fatal(what: &str, errno: i64) -> ! {
    let line = Text::<96>::of(format_args!("FATAL: desktop: {what} errno={errno}\n"));
    sys::write_str(line.as_str());
    sys::exit(1)
}

/// The panel's size, or the part of it one surface can cover.
fn panel_size() -> Size<Pixels> {
    let packed = sys::gfx_framebuffer_size();
    if packed <= 0 {
        fatal("no framebuffer", packed);
    }
    let (width, height) = (packed >> 32, packed & 0xFFFF_FFFF);
    let line = Text::<64>::of(format_args!("gpui: fb {width}x{height} from kernel\n"));
    sys::write_str(line.as_str());
    Size {
        width: px(width.clamp(1, MAX_WIDTH) as i32),
        height: px(height.clamp(1, MAX_HEIGHT) as i32),
    }
}

struct Desktop {
    size: Size<Pixels>,
    pane: Pane,
    shell: Shell,
    machine: Machine,
    turns: Turns,
    pointer: Pointer,
    /// What the strip on the screen was painted with.
    painted_hover: Option<Hit>,
    /// The menu on the screen: which one, its page and the selected row.
    painted_row: Option<(MenuKind, usize, usize)>,
}

impl Desktop {
    fn new() -> Self {
        let size = panel_size();
        let pane = Pane::open(0, 0, size.width.0, size.height.0)
            .unwrap_or_else(|errno| fatal("no surface", errno));
        let mut machine = Machine {
            menu: None,
            menu_surface: MenuSurface::default(),
        };
        let mut shell = Shell::new(view::client(size));
        shell.restore_language(&mut machine);
        Desktop {
            size,
            pane,
            shell,
            machine,
            turns: Turns::default(),
            pointer: Pointer {
                x: size.width.0 / 2,
                y: size.height.0 / 2,
                pressed: false,
            },
            painted_hover: None,
            painted_row: None,
        }
    }

    fn target(&self) -> Target {
        view::target(&self.shell, self.size, self.pointer.x, self.pointer.y)
    }

    fn hover(&self) -> Option<Hit> {
        match self.target() {
            Target::Strip(hit) => Some(hit),
            _ => None,
        }
    }

    /// Paint what changed since the last time, and nothing else.
    fn paint(&mut self) {
        let hover = self.hover();
        let whole = self.shell.take_changed();
        if whole || hover != self.painted_hover {
            let shell = &self.shell;
            self.pane.paint(|canvas| {
                if whole {
                    view::paint(canvas, shell, hover);
                } else {
                    view::paint_strip(canvas, shell, hover);
                }
            });
            self.painted_hover = hover;
            if let Err(errno) = self.pane.present() {
                fatal("cannot paint", errno);
            }
        }
        let row = self.shell.menu_view();
        let shown = self.machine.menu.as_ref().is_some_and(Pane::is_shown);
        if let Some((_, _, selected)) = row
            && (!shown || row != self.painted_row)
            && let Err(errno) = self.paint_menu(selected)
        {
            // Painted at the next turn, with the notice.
            self.shell.menu_failed(&mut self.machine, errno);
        }
        self.painted_row = row;
    }

    fn paint_menu(&mut self, selected: usize) -> Result<(), i64> {
        let place = view::menu(&self.shell, self.size);
        let at = place.frame.origin;
        let rows = place.room();
        if let Some(rows) = self.machine.menu_surface.replace(rows) {
            // First, because both together are more than the kernel gives.
            self.machine.menu = None;
            let size = view::menu_size(self.size, rows);
            match Pane::open(at.x.0, at.y.0, size.width.0, size.height.0) {
                Ok(pane) => self.machine.menu = Some(pane),
                Err(errno) => {
                    self.machine.drop_menu();
                    return Err(errno);
                }
            }
        }
        let Some(pane) = &mut self.machine.menu else {
            return Err(sys::EINVAL);
        };
        pane.place(at.x.0, at.y.0);
        pane.paint(|canvas| view::paint_menu(canvas, &self.shell, &place, selected));
        pane.present()
    }

    /// Handle one record of the event service; false when there was none.
    fn event(&mut self) -> bool {
        let mut record = [0u8; sys::EVENT_RECORD_LEN];
        let waited = sys::gfx_wait_event(&mut record, INPUT_WAIT_MS);
        if waited < 0 {
            fatal("event wait failed", waited);
        }
        if waited != sys::EVENT_RECORD_LEN as i64 {
            return false;
        }
        let Some(event) = sys::EventRecord::from_bytes(&record) else {
            return false;
        };
        match event.kind {
            1 => self.shell.key(&mut self.machine, i64::from(event.a)),
            2 => {
                let pressed = self.pointer.apply(self.size, event.a, event.b, event.c);
                let target = self.target();
                if pressed {
                    self.shell.press(&mut self.machine, target);
                } else if let Target::MenuRow(row) = target {
                    self.shell.select_row(row);
                }
            }
            _ => {}
        }
        true
    }

    /// One turn. Nothing in it waits for a program; the longest wait is for
    /// input, and short.
    fn turn(&mut self) {
        self.shell.poll(&mut self.machine);
        self.paint();
        let mut active = self.event();
        // The event service owns the keyboard after its first claim; this is
        // the serial port, which the tests type on.
        let key = sys::key_read();
        if key != sys::KEY_NONE {
            self.shell.key(&mut self.machine, key);
            active = true;
        }
        if self.turns.due(sys::time(), active) {
            let _ = sys::yield_now();
            self.shell.programs_ran();
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn main() -> ! {
    // First: it claims the console for this process, and with it the keyboard
    // and the event service.
    if sys::console_dims().is_none() {
        sys::write_str("FATAL: desktop: no VGA console\n");
        sys::exit(1);
    }
    if cfg!(feature = "lane-drivers") {
        sys::write_str("lane: the menu lists DRIVERS\n");
    }
    let mut desktop = Desktop::new();
    desktop.paint();
    sys::write_str("DESKTOP_WINDOW_OK\n");
    loop {
        desktop.turn();
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    user_app::panicked("user-desktop", info)
}
