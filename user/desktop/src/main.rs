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
mod dialog;
mod drivers;
mod editor;
#[cfg(not(feature = "fixture"))]
mod gpui_window;
mod http;
mod launcher;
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
    Drivers,
    Chat,
    Editor,
    Terminal,
}

impl Tab {
    fn index(self) -> usize {
        match self {
            Self::Drivers => 0,
            Self::Chat => 1,
            Self::Editor => 2,
            Self::Terminal => 3,
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Drivers => Self::Chat,
            Self::Chat => Self::Editor,
            Self::Editor => Self::Terminal,
            Self::Terminal => Self::Drivers,
        }
    }

    fn from_digit(key: i64) -> Option<Self> {
        match key {
            k if k == b'1' as i64 => Some(Self::Drivers),
            k if k == b'2' as i64 => Some(Self::Chat),
            k if k == b'3' as i64 => Some(Self::Editor),
            k if k == b'4' as i64 => Some(Self::Terminal),
            _ => None,
        }
    }

    fn from_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(Self::Drivers),
            1 => Some(Self::Chat),
            2 => Some(Self::Editor),
            3 => Some(Self::Terminal),
            _ => None,
        }
    }
}

/// Pointer state for the embedded GPUI window's widgets.
/// Tracks hover and press state for buttons and other interactive elements.
#[cfg(not(feature = "fixture"))]
struct GpuiPointerState {
    /// Button index under pointer (None = no button hovered)
    hovered_button: Option<usize>,
    /// Button currently being pressed
    pressed_button: Option<usize>,
    /// Previous hover state for dirty detection
    prev_hovered: Option<usize>,
}

#[cfg(not(feature = "fixture"))]
impl GpuiPointerState {
    fn new() -> Self {
        Self {
            hovered_button: None,
            pressed_button: None,
            prev_hovered: None,
        }
    }

    /// Update hover state based on cursor position.
    /// Uses client_contains to determine if cursor is in GPUI window client rect.
    /// Returns true if hover state changed.
    fn update_hover(&mut self, cursor_x: i32, cursor_y: i32) -> bool {
        let new_hovered = if crate::gpui_window::client_contains(cursor_x, cursor_y) {
            // Cursor is in GPUI window client rect - hover over window content
            Some(0) // Button placeholder: hover over window content
        } else {
            None
        };

        let changed = self.hovered_button != new_hovered;
        if changed {
            sys::write_str("GPUI_HOVER:");
            if new_hovered.is_some() {
                sys::write_str("IN\n");
            } else {
                sys::write_str("OUT\n");
            }
        }
        self.prev_hovered = self.hovered_button;
        self.hovered_button = new_hovered;
        changed
    }

    /// Handle button press event
    fn handle_press(&mut self, pressed: bool) {
        if pressed {
            self.pressed_button = self.hovered_button;
        } else if let Some(btn) = self.pressed_button {
            if Some(btn) == self.hovered_button {
                // Button click completed - would dispatch action here
            }
            self.pressed_button = None;
        }
    }

    /// Get button state for rendering
    #[allow(dead_code)] // Wired for future widget rendering; currently tracking for demo
    fn button_state(&self, button: usize) -> user_gpui::widgets::State {
        if self.pressed_button == Some(button) {
            user_gpui::widgets::State::Pressed
        } else if self.hovered_button == Some(button) {
            user_gpui::widgets::State::Hover
        } else {
            user_gpui::widgets::State::Normal
        }
    }
}

/// Shell-side mirror of the kernel cursor. The 40/41 ABI deliberately carries
/// relative deltas only: clamping at a panel edge can make this shadow drift
/// from the real cursor, which is reported here rather than hidden behind a
/// made-up absolute-position record. Click/hover do not need window dragging.
#[cfg(not(feature = "fixture"))]
#[derive(Clone, Copy, PartialEq, Eq)]
enum BarHit {
    Tab(usize),
    Close(usize),
    Launcher,
}

#[cfg(not(feature = "fixture"))]
struct Pointer {
    x: i32,
    y: i32,
    max_x: i32,
    max_y: i32,
    buttons: u32,
}

#[cfg(not(feature = "fixture"))]
impl Pointer {
    fn new() -> Self {
        let (_, _, framebuffer_width, framebuffer_height) = presenter::geometry();
        Self {
            x: framebuffer_width / 2,
            y: framebuffer_height / 2,
            max_x: framebuffer_width - 1,
            max_y: framebuffer_height - 1,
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

    fn bar_hit(&self) -> Option<BarHit> {
        // Use presenter's pixel-based hit testing for tabs and close buttons
        if let Some(tab) = presenter::hit_test_tab(self.x, self.y) {
            return Some(BarHit::Tab(tab));
        }
        if let Some(close) = presenter::hit_test_close(self.x, self.y) {
            return Some(BarHit::Close(close));
        }
        if presenter::hit_test_launcher(self.x, self.y) {
            return Some(BarHit::Launcher);
        }
        None
    }

    fn launcher_entry(&self) -> Option<usize> {
        let (origin_x, origin_y) = presenter::client_origin();
        presenter::cell_at(self.x - origin_x, self.y - origin_y)
            .and_then(|(col, row)| launcher::entry_at_cell(col, row))
    }
}

fn chrome(screen: &Screen, active: Tab, closed: &[bool; 4], launcher_open: bool) {
    screen.row(0, ATTR_TITLE);
    let starts = [0u16, 9, 20, 33];
    let closes = [8u16, 19, 32, 42];
    let labels: [&[u8]; 4] = [b" 1:drivers ", b" 2:chat ", b" 3:editor ", b" 4:terminal "];
    for index in 0..labels.len() {
        let attr = if index == active.index() {
            ATTR_INVERSE
        } else {
            ATTR_TITLE
        };
        screen.text(starts[index], 0, labels[index], attr);
        screen.cell(
            closes[index],
            0,
            if closed[index] { b' ' } else { b'x' },
            attr,
        );
    }
    screen.text(44, 0, b"Tab/cycle Esc/chat", ATTR_TITLE);
    screen.text(
        54,
        0,
        b"[launcher]",
        if launcher_open {
            ATTR_INVERSE
        } else {
            ATTR_TITLE
        },
    );
    // One bounded uptime field: no date service, allocation or locale. The
    // cell stream changes once per second, independently of pointer motion.
    let seconds = (sys::time().max(0) / 1000) as u64 % 10_000;
    screen.text(72, 0, b"up ", ATTR_TITLE);
    let mut digits = [b'0'; 4];
    for index in 0..digits.len() {
        let shift = 3 - index;
        digits[index] = b'0' + ((seconds / 10u64.pow(shift as u32)) % 10) as u8;
    }
    screen.text(76, 0, &digits, ATTR_TITLE);
}

fn render(
    screen: &Screen,
    active: Tab,
    closed: &[bool; 4],
    launcher_open: bool,
    launcher_selection: usize,
) {
    screen.clear();
    chrome(screen, active, closed, launcher_open);
    match active {
        Tab::Drivers => drivers::render(screen),
        Tab::Chat => chat::render(screen),
        Tab::Editor => editor::render(screen),
        Tab::Terminal => terminal::render(screen),
    }
    if launcher_open {
        launcher::render(screen, launcher_selection, closed);
    }
    screen.flush();
    #[cfg(not(feature = "fixture"))]
    presenter::present();
}

fn switch(active: &mut Tab, closed: &[bool; 4], next: Tab) {
    if closed[next.index()] {
        return;
    }
    if *active == Tab::Editor && next != Tab::Editor {
        editor::save();
    }
    *active = next;
}

fn next_open(active: Tab, closed: &[bool; 4]) -> Tab {
    let mut next = active;
    for _ in 0..4 {
        next = next.next();
        if !closed[next.index()] {
            return next;
        }
    }
    active
}

fn close_tab(active: &mut Tab, closed: &mut [bool; 4], index: usize) {
    if index >= closed.len()
        || closed[index]
        || closed.iter().filter(|is_closed| !**is_closed).count() <= 1
    {
        return;
    }
    if index == Tab::Editor.index() {
        editor::save();
    }
    closed[index] = true;
    if active.index() == index {
        *active = next_open(*active, closed);
    }
}

fn activate_launcher(
    active: &mut Tab,
    closed: &mut [bool; 4],
    launcher_open: &mut bool,
    selection: &mut usize,
    index: usize,
) {
    let Some(index) = launcher::activate(index, selection, closed) else {
        return;
    };
    if let Some(next) = Tab::from_index(index) {
        switch(active, closed, next);
    }
    *launcher_open = false;
}

fn handle_key(
    active: &mut Tab,
    closed: &mut [bool; 4],
    launcher_open: &mut bool,
    launcher_selection: &mut usize,
    key: i64,
    started: i64,
) {
    if *launcher_open {
        if let Some(index) = launcher::key(key, launcher_selection) {
            if index == usize::MAX {
                *launcher_open = false;
            } else {
                activate_launcher(active, closed, launcher_open, launcher_selection, index);
            }
        }
        return;
    }
    // Digits are tab shortcuts while the app is not accepting numeric text;
    // once a prompt/document is being edited they remain ordinary input (so
    // `ping 10.0.2.2` and numeric notes are actually possible).
    let digit_tabs = match *active {
        Tab::Drivers => true, // Drivers tab has no input
        Tab::Chat => !chat::has_input(),
        Tab::Editor => editor::tab_digits(),
        Tab::Terminal => !terminal::has_input(),
    };
    if digit_tabs && let Some(next) = Tab::from_digit(key) {
        switch(active, closed, next);
        return;
    }
    if key == sys::KEY_TAB && (*active != Tab::Editor || !editor::is_modal()) {
        let next = next_open(*active, closed);
        switch(active, closed, next);
        return;
    }
    if key == sys::KEY_ESC {
        match *active {
            Tab::Drivers => summary(b"esc", started),
            Tab::Chat => summary(b"esc", started),
            Tab::Editor if editor::is_modal() => editor::handle_key(key),
            Tab::Editor => {
                editor::save();
                switch(active, closed, Tab::Chat);
            }
            Tab::Terminal => switch(active, closed, Tab::Chat),
        }
        return;
    }
    match *active {
        Tab::Drivers => drivers::handle_key(key),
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
    drivers::init();
    // Production owns the complete client area from its first frame. The
    // compile-time fixture build keeps B4's exact yellow window for its own
    // short desktoptest run; the two modes can never leak into one another.
    #[cfg(not(feature = "fixture"))]
    presenter::init();
    #[cfg(feature = "fixture")]
    window::present();

    // Initialize GPUI content area (full-screen below tab strip)
    #[cfg(not(feature = "fixture"))]
    {
        let (content_x, content_y) = presenter::client_origin();
        let content_y = content_y + presenter::chrome_height();
        let (_, _, fb_width, fb_height) = presenter::geometry();
        let content_width = fb_width - content_x;
        let content_height = fb_height - content_y;
        gpui_window::init(content_x, content_y, content_width, content_height);
    }

    // GPUI window is created lazily when a non-Drivers tab is activated
    #[cfg(not(feature = "fixture"))]
    let mut gpui_win: Option<user_gpui::Window> = None;

    let started = sys::time().max(0);
    let mut last_activity = started;
    let mut idle_polls = 0u32;
    let mut active = Tab::Drivers;
    let mut closed = [false; 4];
    let mut launcher_open = false;
    let mut launcher_selection = 0usize;
    let mut dirty = true;
    #[cfg(not(feature = "fixture"))]
    let mut pointer = Pointer::new();
    #[cfg(not(feature = "fixture"))]
    let mut gpui_pointer = GpuiPointerState::new();
    #[cfg(not(feature = "fixture"))]
    let mut chrome_state = presenter::ChromeState::default();
    #[cfg(not(feature = "fixture"))]
    let mut chrome_dirty = false;
    #[cfg(not(feature = "fixture"))]
    let mut clock_second = started / 1000;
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
        #[cfg(not(feature = "fixture"))]
        if now / 1000 != clock_second {
            clock_second = now / 1000;
            chrome_dirty = true;
        }
        if dirty {
            #[cfg(not(feature = "fixture"))]
            {
                match active {
                    Tab::Drivers => {
                        // Drivers renders directly in presenter, no GPUI window
                        presenter::present_drivers_content();
                        // Close GPUI window if it exists
                        if let Some(mut win) = gpui_win.take() {
                            let _ = win.close();
                        }
                    }
                    Tab::Editor => {
                        if gpui_win.is_none() {
                            gpui_win = gpui_window::present();
                        }
                        if let Some(ref mut win) = gpui_win {
                            crate::gpui_window::paint_editor(win);
                        }
                    }
                    Tab::Chat => {
                        if gpui_win.is_none() {
                            gpui_win = gpui_window::present();
                        }
                        if let Some(ref mut win) = gpui_win {
                            crate::gpui_window::paint_chat(win);
                        }
                    }
                    Tab::Terminal => {
                        if gpui_win.is_none() {
                            gpui_win = gpui_window::present();
                        }
                        if let Some(ref mut win) = gpui_win {
                            crate::gpui_window::paint_terminal(win);
                        }
                    }
                }
            }
            render(&screen, active, &closed, launcher_open, launcher_selection);
            dirty = false;
            #[cfg(not(feature = "fixture"))]
            {
                chrome_dirty = false;
            }
        }
        #[cfg(not(feature = "fixture"))]
        if chrome_dirty {
            chrome(&screen, active, &closed, launcher_open);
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
                        handle_key(
                            &mut active,
                            &mut closed,
                            &mut launcher_open,
                            &mut launcher_selection,
                            i64::from(event.a),
                            started,
                        );
                        if chrome_state.launcher_open != launcher_open {
                            chrome_state.launcher_open = launcher_open;
                            presenter::set_chrome_state(chrome_state);
                        }
                        dirty = true;
                    }
                    2 => {
                        // Apply pointer changes FIRST to get updated position
                        let (press, release) = pointer.apply(event.a, event.b, event.c);

                        // Then check if we're over the GPUI window's client rect
                        // using client_contains with the updated position after apply()
                        let in_gpui_window = {
                            let x = pointer.x;
                            let y = pointer.y;
                            crate::gpui_window::client_contains(x, y)
                        };

                        // Update GPUI pointer state if cursor is in GPUI window
                        #[cfg(not(feature = "fixture"))]
                        if in_gpui_window {
                            if gpui_pointer.update_hover(pointer.x, pointer.y) {
                                // Hover state changed - mark dirty for repaint
                                dirty = true;
                            }
                            if press || release {
                                gpui_pointer.handle_press(press);
                            }
                        }

                        // Chrome hit-testing
                        let hit = pointer.bar_hit();
                        let entry = if launcher_open {
                            pointer.launcher_entry()
                        } else {
                            None
                        };
                        if let Some(entry) = entry
                            && launcher_selection != entry
                        {
                            launcher_selection = entry;
                            dirty = true;
                        }
                        let mut next_state = chrome_state;
                        next_state.hovered_tab = match hit {
                            Some(BarHit::Tab(index)) => Some(index),
                            _ => None,
                        };
                        next_state.hovered_close = match hit {
                            Some(BarHit::Close(index)) => Some(index),
                            _ => None,
                        };
                        next_state.hovered_launcher = hit == Some(BarHit::Launcher);
                        if press {
                            next_state.pressed_tab = next_state.hovered_tab;
                            next_state.pressed_close = next_state.hovered_close;
                            next_state.pressed_launcher = next_state.hovered_launcher;
                            if let Some(entry) = entry {
                                activate_launcher(
                                    &mut active,
                                    &mut closed,
                                    &mut launcher_open,
                                    &mut launcher_selection,
                                    entry,
                                );
                                dirty = true;
                            } else {
                                match hit {
                                    Some(BarHit::Tab(index)) => {
                                        if let Some(next) = Tab::from_index(index) {
                                            launcher_open = false;
                                            switch(&mut active, &closed, next);
                                            dirty = true;
                                        }
                                    }
                                    Some(BarHit::Close(index)) => {
                                        close_tab(&mut active, &mut closed, index);
                                        dirty = true;
                                    }
                                    Some(BarHit::Launcher) => {
                                        launcher_open = !launcher_open;
                                        launcher_selection = active.index();
                                        dirty = true;
                                    }
                                    None => {}
                                }
                            }
                        }
                        if release {
                            next_state.pressed_tab = None;
                            next_state.pressed_close = None;
                            next_state.pressed_launcher = false;
                        }
                        next_state.launcher_open = launcher_open;
                        // Update driver count in chrome state from drivers tab
                        if active == Tab::Drivers {
                            let driver_count = crate::drivers::get_count();
                            if next_state.driver_count != driver_count {
                                next_state.driver_count = driver_count;
                            }
                        }
                        if next_state != chrome_state {
                            chrome_state = next_state;
                            presenter::set_chrome_state(chrome_state);
                            chrome_dirty = true;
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
            handle_key(
                &mut active,
                &mut closed,
                &mut launcher_open,
                &mut launcher_selection,
                key,
                started,
            );
            #[cfg(not(feature = "fixture"))]
            if chrome_state.launcher_open != launcher_open {
                chrome_state.launcher_open = launcher_open;
                presenter::set_chrome_state(chrome_state);
            }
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
