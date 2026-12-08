//! M2: a bounded, tabbed ring-3 desktop over the existing user syscall ABI.
//! No allocator and no direct hardware access; each app owns fixed seeded
//! static storage and renders through the staged 80x25 VGA service. Production
//! also presents that unchanged cell stream across the whole panel with AA
//! glyphs; the `fixture` build instead exposes only the yellow pixel fixture.

#![no_std]
#![no_main]
#![deny(unsafe_op_in_unsafe_fn)]

use userlib as sys;

core::arch::global_asm!(include_str!("../start.S"), options(att_syntax));

mod chat;
mod editor;
mod http;
#[cfg(not(feature = "fixture"))]
mod presenter;
mod terminal;
mod util;
#[cfg(feature = "fixture")]
mod window;

use util::{ATTR_INVERSE, ATTR_TITLE, Screen};

const IDLE_MS: i64 = 240_000;
const IDLE_POLL_FALLBACK: u32 = 20_000_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Chat,
    Editor,
    Terminal,
}

impl Tab {
    fn index(self) -> usize {
        match self {
            Self::Chat => 0,
            Self::Editor => 1,
            Self::Terminal => 2,
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Chat => Self::Editor,
            Self::Editor => Self::Terminal,
            Self::Terminal => Self::Chat,
        }
    }

    fn from_digit(key: i64) -> Option<Self> {
        match key {
            k if k == b'1' as i64 => Some(Self::Chat),
            k if k == b'2' as i64 => Some(Self::Editor),
            k if k == b'3' as i64 => Some(Self::Terminal),
            _ => None,
        }
    }

    fn from_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(Self::Chat),
            1 => Some(Self::Editor),
            2 => Some(Self::Terminal),
            _ => None,
        }
    }
}

/// Shell-side mirror of the kernel cursor. The 40/41 ABI deliberately carries
/// relative deltas only: clamping at a panel edge can make this shadow drift
/// from the real cursor, which is reported here rather than hidden behind a
/// made-up absolute-position record. Click/hover do not need window dragging.
#[cfg(not(feature = "fixture"))]
struct Pointer {
    x: i32,
    y: i32,
    max_x: i32,
    max_y: i32,
    surface_width: i32,
    buttons: u32,
}

#[cfg(not(feature = "fixture"))]
impl Pointer {
    fn new() -> Self {
        let (surface_width, _, framebuffer_width, framebuffer_height) = presenter::geometry();
        Self {
            x: framebuffer_width / 2,
            y: framebuffer_height / 2,
            max_x: framebuffer_width - 1,
            max_y: framebuffer_height - 1,
            surface_width,
            buttons: 0,
        }
    }

    /// Apply one record and return `(left-press, left-release)` edges.
    fn apply(&mut self, dx: i32, dy: i32, buttons: u32) -> (bool, bool) {
        self.x = self.x.saturating_add(dx).clamp(0, self.max_x);
        self.y = self.y.saturating_add(dy).clamp(0, self.max_y);
        let was_down = self.buttons & 1 != 0;
        let is_down = buttons & 1 != 0;
        self.buttons = buttons;
        (!was_down && is_down, was_down && !is_down)
    }

    fn hovered_tab(&self) -> Option<usize> {
        let (origin_x, origin_y) = presenter::client_origin();
        let x = self.x - origin_x;
        let y = self.y - origin_y;
        if x < 0 || y < 0 || y >= presenter::bar_height() || self.surface_width <= 0 {
            return None;
        }
        let col = (i64::from(x) * 80 / i64::from(self.surface_width)) as usize;
        match col.min(79) {
            0..=8 => Some(0),
            9..=19 => Some(1),
            20..=32 => Some(2),
            _ => None,
        }
    }
}

fn chrome(screen: &Screen, active: Tab) {
    screen.row(0, ATTR_TITLE);
    let names = [b"chat".as_slice(), b"editor", b"terminal"];
    let mut x = 0u16;
    for (index, name) in names.iter().enumerate() {
        let attr = if index == active.index() {
            ATTR_INVERSE
        } else {
            ATTR_TITLE
        };
        let mut label = [b' '; 20];
        let mut len = 0usize;
        let _ = util::append(&mut label, &mut len, b" ");
        let _ = util::append_u64(&mut label, &mut len, (index + 1) as u64);
        let _ = util::append(&mut label, &mut len, b":");
        let _ = util::append(&mut label, &mut len, name);
        let _ = util::append(&mut label, &mut len, b" ");
        x = screen.text(x, 0, &label[..len], attr);
        x = screen.text(x, 0, b" ", ATTR_TITLE);
    }
    if x < screen.cols {
        screen.text(x, 0, b"Tab/cycle Esc/chat", ATTR_TITLE);
    }
}

fn render(screen: &Screen, active: Tab) {
    screen.clear();
    chrome(screen, active);
    match active {
        Tab::Chat => chat::render(screen),
        Tab::Editor => editor::render(screen),
        Tab::Terminal => terminal::render(screen),
    }
    screen.flush();
    #[cfg(not(feature = "fixture"))]
    presenter::present();
}

fn switch(active: &mut Tab, next: Tab) {
    if *active == Tab::Editor && next != Tab::Editor {
        editor::save();
    }
    *active = next;
}

fn handle_key(active: &mut Tab, key: i64, started: i64) {
    // Digits are tab shortcuts while the app is not accepting numeric text;
    // once a prompt/document is being edited they remain ordinary input (so
    // `ping 10.0.2.2` and numeric notes are actually possible).
    let digit_tabs = match *active {
        Tab::Chat => !chat::has_input(),
        Tab::Editor => editor::tab_digits(),
        Tab::Terminal => !terminal::has_input(),
    };
    if digit_tabs && let Some(next) = Tab::from_digit(key) {
        switch(active, next);
        return;
    }
    if key == sys::KEY_TAB {
        let next = active.next();
        switch(active, next);
        return;
    }
    if key == sys::KEY_ESC {
        match *active {
            Tab::Chat => summary(b"esc", started),
            Tab::Editor => {
                editor::save();
                switch(active, Tab::Chat);
            }
            Tab::Terminal => switch(active, Tab::Chat),
        }
        return;
    }
    match *active {
        Tab::Chat => chat::key(key),
        Tab::Editor => editor::handle_key(key),
        Tab::Terminal => terminal::key(key),
    }
}

fn summary(reason: &[u8], started: i64) -> ! {
    editor::save();
    let uptime = sys::time().max(0).saturating_sub(started) / 1000;
    let mut line = [b' '; 112];
    let mut len = 0usize;
    let _ = util::append(&mut line, &mut len, b"desktop: reason=");
    let _ = util::append(&mut line, &mut len, reason);
    let _ = util::append(&mut line, &mut len, b" uptime_s=");
    let _ = util::append_u64(&mut line, &mut len, uptime as u64);
    let _ = util::append(&mut line, &mut len, b" chats=");
    let _ = util::append_u64(&mut line, &mut len, chat::sent());
    let _ = util::append(&mut line, &mut len, b" commands=");
    let _ = util::append_u64(&mut line, &mut len, terminal::commands() as u64);
    let _ = util::append(&mut line, &mut len, b" notes=");
    let _ = util::append_u64(&mut line, &mut len, editor::document_len() as u64);
    let _ = sys::log_write(&line[..len.min(line.len())]);
    sys::exit(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn main() -> ! {
    // VgaDims is deliberately first: it claims the console and publishes the
    // process VMAs used by every later user pointer syscall.
    let (cols, rows) = match sys::console_dims() {
        Some((cols, rows)) if cols > 0 && rows > 0 => (cols, rows),
        _ => {
            sys::write_str("FATAL: desktop: no VGA console\n");
            sys::exit(1);
        }
    };
    let screen = Screen::new(cols, rows);
    chat::init();
    editor::init();
    terminal::init();
    // Production owns the complete client area from its first frame. The
    // compile-time fixture build keeps B4's exact yellow window for its own
    // short desktoptest run; the two modes can never leak into one another.
    #[cfg(not(feature = "fixture"))]
    presenter::init();
    #[cfg(feature = "fixture")]
    window::present();

    let started = sys::time().max(0);
    let mut last_activity = started;
    let mut idle_polls = 0u32;
    let mut active = Tab::Chat;
    let mut dirty = true;
    #[cfg(not(feature = "fixture"))]
    let mut pointer = Pointer::new();
    #[cfg(not(feature = "fixture"))]
    let mut chrome_state = presenter::ChromeState::default();
    #[cfg(not(feature = "fixture"))]
    let mut chrome_dirty = false;
    loop {
        let now = sys::time().max(0);
        if now.saturating_sub(last_activity) >= IDLE_MS {
            summary(b"idle", started);
        }
        if idle_polls >= IDLE_POLL_FALLBACK && now <= started {
            // Fallback only for a stuck/unavailable clock; a working clock
            // always gets the full 240 s rather than a scheduler-speed cap.
            summary(b"clock-stuck", started);
        }
        if dirty {
            render(&screen, active);
            dirty = false;
            #[cfg(not(feature = "fixture"))]
            {
                chrome_dirty = false;
            }
        }
        #[cfg(not(feature = "fixture"))]
        if chrome_dirty {
            chrome(&screen, active);
            screen.flush();
            presenter::present_chrome();
            chrome_dirty = false;
        }

        let mut activity = false;
        #[cfg(not(feature = "fixture"))]
        {
            let mut record = [0u8; sys::EVENT_RECORD_LEN];
            let waited = sys::gfx_wait_event(&mut record, 10);
            if waited < 0 {
                sys::write_str("FATAL: desktop: event wait failed\n");
                sys::exit(1);
            }
            if waited == sys::EVENT_RECORD_LEN as i64
                && let Some(event) = sys::EventRecord::from_bytes(&record)
            {
                activity = true;
                match event.kind {
                    1 => {
                        handle_key(&mut active, i64::from(event.a), started);
                        dirty = true;
                    }
                    2 => {
                        let (press, release) = pointer.apply(event.a, event.b, event.c);
                        let hovered = pointer.hovered_tab();
                        if chrome_state.hovered_tab != hovered {
                            chrome_state.hovered_tab = hovered;
                            chrome_dirty = true;
                        }
                        if press {
                            chrome_state.pressed_tab = hovered;
                            chrome_dirty = true;
                            if let Some(next) = hovered.and_then(Tab::from_index)
                                && next != active
                            {
                                switch(&mut active, next);
                                dirty = true;
                            }
                        }
                        if release {
                            if chrome_state.pressed_tab.take().is_some() {
                                chrome_dirty = true;
                            }
                        }
                        if chrome_dirty {
                            presenter::set_chrome_state(chrome_state);
                        }
                    }
                    _ => {}
                }
            }
        }

        // The event service owns keyboard input after its first claim;
        // `key_read` remains the serial-input fallback used by desktoptest.
        let key = sys::key_read();
        if key != sys::KEY_NONE {
            activity = true;
            handle_key(&mut active, key, started);
            dirty = true;
        }
        if activity {
            idle_polls = 0;
            last_activity = sys::time().max(0);
        } else {
            idle_polls = idle_polls.saturating_add(1);
            let _ = sys::yield_now();
        }
    }
}

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    let _ = sys::log_write(b"desktop: panic");
    sys::write_str("FATAL: user-desktop panic\n");
    sys::exit(1)
}
