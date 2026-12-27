//! The life of a program: start, show, keys, hide.

use user_gpui::{Canvas, tab_strip};
use userlib as sys;

use crate::pane::Pane;
use crate::protocol::{Folder, Inbox, Message, ToApp, ToShell};
use crate::text::Text;

/// What a program does; everything else is [`run`]'s.
pub trait App {
    /// Paint the whole canvas. Its size never changes.
    fn paint(&mut self, canvas: &mut Canvas<'_>);

    /// A key code of `userlib`, while the tab is active. True to repaint.
    ///
    /// The program answers nothing until this returns, nor until `paint` or
    /// `tick` do. The shell ends a program that does not hide its window in two
    /// seconds, so long work goes into `tick`, piece by piece.
    fn key(&mut self, key: i32) -> bool;

    /// Called on every turn, also while hidden. True to repaint.
    fn tick(&mut self) -> bool {
        false
    }

    /// A folder to ask the person for, called on every turn. The program has
    /// only its own files, in `/APP/<NAME>`; every other path is `EPERM`.
    fn wants_folder(&mut self) -> Option<Folder> {
        None
    }

    /// The answer: where the folder is, which the program may use until it
    /// ends, or the errno. `EPERM` is the person's no. True to repaint.
    fn folder(&mut self, _folder: Folder, _answer: Result<&'static str, i64>) -> bool {
        false
    }
}

/// Bottom of the argv block that the kernel's spawn writes into the child's
/// stack (`spawn::ARGV_BASE`, 64 KiB stack).
const ARGV_BASE: usize = 0x0000_0080_3fff_0100;
/// Where the spawning pid is in that block (`u64`).
const ARGV_PARENT_OFF: usize = 0x18;
/// How long the shell may take to send the first show.
const START_MS: i64 = 10_000;
/// A call of another program that blocks in the kernel stops the shell while
/// the clock goes on, so the shell gets at least this many turns.
const START_MIN_POLLS: u32 = 50;
/// The same without a clock: a yield takes up to one 10 ms tick.
const START_POLLS: u32 = 100_000;

/// The process that spawned this one; `None` when nobody did.
fn parent_pid() -> Option<u32> {
    // SAFETY: both words are inside this process's own stack pages, mapped
    // user-RW, 8-byte aligned and zeroed by the loader, so a process that was
    // never spawned reads `argc == 0`. The kernel wrote them before the first
    // instruction of this process and nothing here writes there.
    #[allow(unsafe_code)]
    let (argc, parent) = unsafe {
        (
            core::ptr::read_volatile(ARGV_BASE as *const u64),
            core::ptr::read_volatile((ARGV_BASE + ARGV_PARENT_OFF) as *const u64),
        )
    };
    (argc != 0).then_some(parent as u32)
}

fn send(shell: u32, message: ToShell) {
    // Without an answer the shell ends this program, so there is nothing to do
    // about one that could not be sent.
    let _ = sys::ipc_send(sys::ipc_handle(shell), message.encode().as_bytes());
}

fn fail(what: &str, errno: i64) -> ! {
    let line = Text::<96>::of(format_args!("FATAL: app: {what} errno={errno}\n"));
    sys::write_str(line.as_str());
    sys::exit(1)
}

/// The end of `program` after a panic, for its `#[panic_handler]`: say where on
/// the serial port, and exit with an error.
pub fn panicked(program: &str, info: &core::panic::PanicInfo<'_>) -> ! {
    let line = match info.location() {
        Some(at) => Text::<200>::of(format_args!(
            "FATAL: {program} panic at {}:{}\n",
            at.file(),
            at.line()
        )),
        None => Text::of(format_args!("FATAL: {program} panic\n")),
    };
    sys::write_str(line.as_str());
    sys::exit(1)
}

fn draw(app: &mut impl App, pane: &mut Pane) -> Result<(), i64> {
    pane.paint(|canvas| {
        app.paint(canvas);
        tab_strip::round_client(canvas);
    });
    pane.present()
}

/// Run `app` as a tab of the desktop until the shell ends this process.
pub fn run(mut app: impl App) -> ! {
    let Some(shell) = parent_pid() else {
        fail("only the desktop starts programs", 0)
    };
    let mut inbox = Inbox::<ToApp>::new();

    let started = sys::time();
    let mut polls = 0;
    let (pid, client) = loop {
        match inbox.next(sys::ipc_recv) {
            Some(ToApp::Show { pid, client }) => break (pid, client),
            Some(_) => {}
            None => {
                polls += 1;
                let late = sys::time().saturating_sub(started) > START_MS;
                if polls > START_POLLS || (late && polls > START_MIN_POLLS) {
                    fail("the shell does not answer", 0);
                }
                let _ = sys::yield_now();
            }
        }
    };
    let opened = Pane::open(
        client.x.into(),
        client.y.into(),
        client.width.into(),
        client.height.into(),
    )
    .and_then(|mut pane| draw(&mut app, &mut pane).map(|()| pane));
    let mut pane = match opened {
        Ok(pane) => pane,
        Err(errno) => {
            let errno = errno as i32;
            send(shell, ToShell::Failed { pid, errno });
            // Not a crash: the message says what happened.
            sys::exit(0)
        }
    };
    send(shell, ToShell::Shown { pid });

    let mut stale = false;
    loop {
        while let Some(message) = inbox.next(sys::ipc_recv) {
            match message {
                ToApp::Show { .. } => {
                    if let Err(errno) = draw(&mut app, &mut pane) {
                        fail("cannot show the window", errno);
                    }
                    stale = false;
                    send(shell, ToShell::Shown { pid });
                }
                ToApp::Hide => {
                    if let Err(errno) = pane.hide() {
                        fail("cannot hide the window", errno);
                    }
                    send(shell, ToShell::Hidden { pid });
                }
                ToApp::Key(key) => stale |= app.key(key),
                ToApp::Folder {
                    folder,
                    place,
                    errno,
                } => {
                    let answer = match folder.places().get(usize::from(place)) {
                        Some(path) if errno == 0 => Ok(*path),
                        _ => Err(errno.into()),
                    };
                    stale |= app.folder(folder, answer);
                }
            }
        }
        stale |= app.tick();
        if let Some(folder) = app.wants_folder() {
            send(shell, ToShell::Ask { pid, folder });
        }
        if stale && pane.is_shown() {
            if let Err(errno) = draw(&mut app, &mut pane) {
                fail("cannot paint the window", errno);
            }
            stale = false;
        }
        // The kernel parks a program that has nothing else to do.
        let _ = sys::yield_now();
    }
}
