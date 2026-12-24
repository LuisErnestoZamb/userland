//! A deliberately small terminal. `ping` is an honest TCP reachability probe:
//! the current user ABI has no ICMP operation, so the command says exactly what
//! it measured instead of pretending a refused TCP port is an ICMP reply.

use userlib as sys;

use crate::util::{
    ATTR_INVERSE, ATTR_TEXT, ATTR_TITLE, Screen, append_i64, append_u64, draw_wrapped, trim,
};

const OUTPUT_CAP: usize = 12 * 1024;
const INPUT_CAP: usize = 384;
const SCROLL_PAGE: usize = 16;

struct Terminal {
    output: [u8; OUTPUT_CAP],
    output_len: usize,
    input: [u8; INPUT_CAP],
    input_len: usize,
    scroll: usize,
    commands: u64,
    loaded: bool,
}

impl Terminal {
    const fn new() -> Self {
        Self {
            output: [b' '; OUTPUT_CAP],
            output_len: 0,
            input: [b' '; INPUT_CAP],
            input_len: 0,
            scroll: 0,
            commands: 0,
            loaded: false,
        }
    }

    fn output_bytes(&mut self, bytes: &[u8]) {
        if bytes.len() >= OUTPUT_CAP {
            let start = bytes.len() - (OUTPUT_CAP - 1);
            self.output[..OUTPUT_CAP - 1].copy_from_slice(&bytes[start..]);
            self.output_len = OUTPUT_CAP - 1;
            return;
        }
        let required = self
            .output_len
            .saturating_add(bytes.len())
            .saturating_sub(OUTPUT_CAP);
        if required > 0 {
            let mut drop = required.min(self.output_len);
            // Prefer a line boundary so retained scrollback remains readable.
            while drop < self.output_len && self.output[drop] != b'\n' {
                drop += 1;
            }
            if drop < self.output_len {
                drop += 1;
            } else {
                drop = required.min(self.output_len);
            }
            self.output.copy_within(drop..self.output_len, 0);
            self.output_len -= drop;
        }
        let end = self.output_len + bytes.len();
        self.output[self.output_len..end].copy_from_slice(bytes);
        self.output_len = end;
    }

    fn output_line(&mut self, bytes: &[u8]) {
        self.output_bytes(bytes);
        self.output_bytes(b"\n");
    }

    fn output_number(&mut self, value: i64) {
        let mut number = [b' '; 24];
        let mut len = 0usize;
        let _ = append_i64(&mut number, &mut len, value);
        self.output_bytes(&number[..len]);
    }

    fn output_errno(&mut self, prefix: &[u8], error: i64) {
        self.output_bytes(prefix);
        self.output_number(error);
        self.output_bytes(b"\n");
    }

    fn ping(&mut self, argument: &[u8]) {
        let Some(ip) = parse_ipv4(argument) else {
            self.output_line(b"usage: ping <a.b.c.d>  (TCP/80 probe; no ICMP in ABI)");
            return;
        };
        self.output_bytes(b"ping ");
        self.output_bytes(argument);
        self.output_bytes(b": TCP/80 probe (not ICMP) ... ");
        let started = sys::time().max(0);
        let handle = sys::sock_connect(&ip, 80);
        let elapsed = sys::time().max(0).saturating_sub(started);
        if handle > 0 {
            let _ = sys::sock_close(handle);
            self.output_bytes(b"reachable, connect=");
            self.output_number(elapsed);
            self.output_bytes(b" ms\n");
        } else {
            self.output_bytes(b"no connect, errno=");
            self.output_number(handle);
            self.output_bytes(b"; a closed/filtered port is not an ICMP result\n");
        }
    }

    fn resolve(&mut self, argument: &[u8]) {
        if argument.is_empty()
            || argument.len() > 253
            || argument.iter().any(|b| b.is_ascii_whitespace())
        {
            self.output_line(b"usage: resolve <host>");
            return;
        }
        let mut ip = [b' '; 4];
        let result = sys::dns_resolve(argument, &mut ip);
        if result < 0 {
            self.output_errno(b"resolve: errno ", result);
            return;
        }
        self.output_bytes(argument);
        self.output_bytes(b" -> ");
        for (index, octet) in ip.iter().enumerate() {
            if index != 0 {
                self.output_bytes(b".");
            }
            let mut number = [b' '; 3];
            let mut len = 0usize;
            let _ = append_u64(&mut number, &mut len, *octet as u64);
            self.output_bytes(&number[..len]);
        }
        self.output_bytes(b"\n");
    }

    fn uptime(&mut self) {
        let now = sys::time();
        if now < 0 {
            self.output_errno(b"uptime: time errno ", now);
            return;
        }
        self.output_bytes(b"up ");
        self.output_number(now / 1000);
        self.output_bytes(b" s (");
        self.output_number(now);
        self.output_bytes(b" ms since boot)\n");
    }

    fn file_result(&mut self, result: i64) {
        if result == 0 {
            self.output_line(b"ok");
        } else {
            self.output_errno(b"errno ", result);
        }
    }

    fn execute(&mut self) {
        let mut command = [b' '; INPUT_CAP];
        let length = self.input_len;
        command[..length].copy_from_slice(&self.input[..length]);
        self.input_len = 0;
        self.scroll = 0;

        self.output_bytes(b"$ ");
        self.output_line(&command[..length]);
        let line = trim(&command[..length]);
        if line.is_empty() {
            return;
        }
        self.commands = self.commands.saturating_add(1);
        let split = line.iter().position(|b| b.is_ascii_whitespace());
        let (name, argument) = match split {
            Some(at) => (&line[..at], trim(&line[at..])),
            None => (line, b"".as_slice()),
        };

        match name {
            b"help" => {
                self.output_line(b"help | echo <text> | uptime | ping <a.b.c.d> | resolve <host>");
                self.output_line(b"rm <file> | mv <file> <new name>");
                self.output_line(
                    b"ping uses TCP/80 reachability because this ABI has no ICMP syscall",
                );
            }
            b"echo" => self.output_line(argument),
            b"uptime" => self.uptime(),
            b"ping" => self.ping(argument),
            b"resolve" => self.resolve(argument),
            b"rm" => self.file_result(sys::fs_unlink(argument)),
            b"mv" => {
                let split = argument.iter().position(|b| b.is_ascii_whitespace());
                let (old, new) = argument.split_at(split.unwrap_or(argument.len()));
                self.file_result(sys::fs_rename(old, trim(new)));
            }
            _ => self.output_line(b"unknown command; type help"),
        }
    }
}

static mut TERMINAL: Terminal = Terminal::new();

fn terminal() -> &'static mut Terminal {
    // SAFETY: one single-threaded CPL3 process; only this accessor exposes the
    // space-seeded static and no interrupt handler touches user memory.
    unsafe { &mut *core::ptr::addr_of_mut!(TERMINAL) }
}

fn parse_ipv4(bytes: &[u8]) -> Option<[u8; 4]> {
    let mut ip = [0u8; 4];
    let mut octet = 0usize;
    let mut value = 0u16;
    let mut digits = 0usize;
    for &byte in bytes {
        if byte == b'.' {
            if octet >= 3 || digits == 0 || value > 255 {
                return None;
            }
            ip[octet] = value as u8;
            octet += 1;
            value = 0;
            digits = 0;
        } else if byte.is_ascii_digit() && digits < 3 {
            value = value * 10 + (byte - b'0') as u16;
            digits += 1;
        } else {
            return None;
        }
    }
    if octet == 3 && digits != 0 && value <= 255 {
        ip[3] = value as u8;
        Some(ip)
    } else {
        None
    }
}

pub fn init() {
    if terminal().loaded {
        return;
    }
    terminal().loaded = true;
    terminal().output_line(b"reemplazo terminal - type help");
}

pub fn has_input() -> bool {
    terminal().input_len != 0
}

pub fn commands() -> u64 {
    terminal().commands
}

pub fn key(key: i64) {
    init();
    if key == sys::KEY_ENTER {
        terminal().execute();
        return;
    }
    let this = terminal();
    match key {
        sys::KEY_BACKSPACE => {
            if this.input_len > 0 {
                this.input_len -= 1;
            }
        }
        sys::KEY_UP => this.scroll = this.scroll.saturating_add(1),
        sys::KEY_DOWN => this.scroll = this.scroll.saturating_sub(1),
        sys::KEY_PGUP => this.scroll = this.scroll.saturating_add(SCROLL_PAGE),
        sys::KEY_PGDN => this.scroll = this.scroll.saturating_sub(SCROLL_PAGE),
        sys::KEY_HOME => this.scroll = usize::MAX / 4,
        sys::KEY_END => this.scroll = 0,
        0x20..=0x7e => {
            if this.input_len < INPUT_CAP {
                let at = this.input_len;
                this.input[at] = key as u8;
                this.input_len += 1;
            } else {
                this.output_line(b"input line full");
            }
        }
        _ => {}
    }
}

pub fn render(screen: &Screen) {
    let this = terminal();
    screen.row(1, ATTR_TITLE);
    screen.text(
        0,
        1,
        b" terminal  help echo uptime ping resolve rm mv  |  Esc: chat",
        ATTR_TITLE,
    );
    let height = (screen.rows as usize).saturating_sub(3).max(1);
    let total = crate::util::wrapped_count(&this.output[..this.output_len], screen.cols as usize);
    this.scroll = this.scroll.min(total.saturating_sub(height));
    let first = total
        .saturating_sub(height)
        .saturating_sub(this.scroll)
        .min(total.saturating_sub(1));
    let _ = draw_wrapped(
        screen,
        &this.output[..this.output_len],
        2,
        height,
        screen.cols as usize,
        first,
        ATTR_TEXT,
    );

    let y = screen.rows.saturating_sub(1);
    screen.row(y, ATTR_INVERSE);
    let mut x = screen.text(0, y, b"$ ", ATTR_INVERSE);
    let available = (screen.cols as usize).saturating_sub(3).max(1);
    let start = this.input_len.saturating_sub(available);
    x = screen.text(x, y, &this.input[start..this.input_len], ATTR_INVERSE);
    if x < screen.cols {
        screen.cell(x, y, b' ', ATTR_TITLE);
    }
}

/// Render the terminal into a GPUI canvas (no VGA cells). Pure pixel
/// painting over the terminal's own output/input state.
/// Content area only - chrome (tab strip + status bar) is handled by gpui_app.
pub fn paint_gpui(
    canvas: &mut user_gpui::Canvas<'_>,
    bounds: user_gpui::Bounds<user_gpui::Pixels>,
) {
    use user_gpui::{Point, Rect, Size, px, text, widgets};
    init();

    canvas.fill_rect(bounds, widgets::SUNKEN);

    let x0 = bounds.origin.x.0;
    let y0 = bounds.origin.y.0;
    let width = bounds.size.width.0;
    let height = bounds.size.height.0;

    // Title caption at top
    let title_y = y0 + widgets::PAD;
    canvas.draw_text_sized(
        Point {
            x: px(x0 + widgets::PAD),
            y: px(title_y),
        },
        "Terminal",
        widgets::MUTED,
        widgets::SUNKEN,
        text::CAPTION_PX,
    );

    let this = terminal();

    // Output: simple byte wrapping at the measured average column width.
    let scroll_top = title_y + 18; // CAPTION_PX line height + small gap
    let body_bottom = height - widgets::BAR_H - widgets::GAP;
    let max_lines = ((body_bottom - scroll_top) / text::LINE_HEIGHT).max(1) as usize;
    let max_cols = ((width - 2 * widgets::PAD - 6) / 7).max(8) as usize;

    // Enough for the 1280x800 panel at 7 px per column.
    const ROW_COLS: usize = 184;
    const ROWS: usize = 48;
    let mut ring: [[u8; ROW_COLS]; ROWS] = [[b' '; ROW_COLS]; ROWS];
    let mut ring_len: [usize; ROWS] = [0; ROWS];
    let mut ring_n: usize = 0;
    let mut rcol: usize = 0;
    let mut rrow: [u8; ROW_COLS] = [b' '; ROW_COLS];
    let mut rlen: usize = 0;
    fn push_row(
        ring: &mut [[u8; ROW_COLS]; ROWS],
        ring_len: &mut [usize; ROWS],
        ring_n: &mut usize,
        rrow: &[u8; ROW_COLS],
        rlen: usize,
    ) {
        let slot = *ring_n % ROWS;
        ring[slot] = *rrow;
        ring_len[slot] = rlen;
        *ring_n += 1;
    }
    for &b in &this.output[..this.output_len] {
        if b == b'\n' {
            push_row(&mut ring, &mut ring_len, &mut ring_n, &rrow, rlen);
            rrow = [b' '; ROW_COLS];
            rlen = 0;
            rcol = 0;
            continue;
        }
        if rcol >= max_cols {
            push_row(&mut ring, &mut ring_len, &mut ring_n, &rrow, rlen);
            rrow = [b' '; ROW_COLS];
            rlen = 0;
            rcol = 0;
        }
        let ch = if b.is_ascii_graphic() || b == b' ' {
            b
        } else {
            b'?'
        };
        if rlen < ROW_COLS {
            rrow[rlen] = ch;
            rlen += 1;
        }
        rcol += 1;
    }
    if rlen > 0 || this.output_len == 0 {
        push_row(&mut ring, &mut ring_len, &mut ring_n, &rrow, rlen);
    }
    let total = ring_n;
    let show = max_lines.min(ROWS).min(total);
    let start = total.saturating_sub(show);
    for i in 0..show {
        let idx = (start + i) % ROWS;
        let len = ring_len[idx].min(max_cols).min(ROW_COLS);
        if len == 0 {
            continue;
        }
        if let Ok(s) = core::str::from_utf8(&ring[idx][..len]) {
            canvas.draw_text_sized(
                Point {
                    x: px(x0 + widgets::PAD),
                    y: px(scroll_top + (i as i32) * text::LINE_HEIGHT),
                },
                s,
                widgets::TERMINAL_TEXT,
                widgets::SUNKEN,
                text::BODY_PX,
            );
        }
    }
    widgets::scrollbar(
        canvas,
        Rect {
            origin: Point {
                x: bounds.origin.x,
                y: px(scroll_top),
            },
            size: Size {
                width: bounds.size.width,
                height: px(height - (scroll_top - y0) - widgets::BAR_H),
            },
        },
        total,
        max_lines,
        0,
    );

    let value = core::str::from_utf8(&this.input[..this.input_len]).unwrap_or("");
    widgets::input_bar(canvas, bounds, "$", value, widgets::State::Normal);
}
