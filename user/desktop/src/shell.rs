//! The shell: one process per tab, at most one of their windows on the screen,
//! and no wait at all.
//!
//! Nothing here waits for a program. An input changes the tabs at once;
//! [`Shell::poll`], called at every turn of the main loop, then takes the next
//! step towards them: the program on the screen is asked to hide its window,
//! the active tab's one is started if it is new, and asked to show its own.
//! Between two steps the pointer, the keys, the menu and the strip go on. A
//! program that does not answer in time is ended and its tab closed.
//!
//! What a person can do meanwhile is what they can always do: go to another
//! tab, close any (also the one that is opening, which cancels it), and open
//! the menu and another program. The last thing they asked for wins.
//!
//! A tab is where a program is shown instead of a window, and nothing more: no
//! program runs until a person opens it, and closing its tab ends the process
//! and takes its exit code, so that the kernel frees all it had. The shell
//! knows no program by name; it reads the list when a person asks for it.

use user_app::Text;
use user_app::protocol::{Client, Inbox, Message, ToApp, ToShell};
use user_gpui::tab_strip::{Hit, MAX_TABS};
use userlib as sys;

use crate::launcher::{self, Choice};
use crate::notice::{Notice, Status};
use crate::programs::{Name, Programs};
use crate::tabs::{Tab, Tabs};

/// How long a program may take to start and show its first window.
pub const OPEN_MS: i64 = 5_000;
/// How long it may take to show or hide its window otherwise.
pub const ANSWER_MS: i64 = 2_000;
/// How long the kernel may take to report a process that was ended.
const REAP_MS: i64 = 2_000;
/// When the computer is slow the clock goes on without the programs. So no time
/// is over before they had this many turns.
const MIN_TURNS: u32 = 50;
/// A turn without input, for a machine without a clock.
const TURN_MS: i64 = 10;
/// Most bytes read from the inbox in one poll, so that a program that never
/// stops sending does not stop the shell. The inbox holds half of it.
const INBOX_BUDGET: usize = 2 * sys::IPC_CAP;

/// The system calls the shell needs, each answering like `userlib`'s.
pub trait System {
    fn app_list(&mut self, out: &mut [u8]) -> i64;
    fn spawn_path(&mut self, path: &[u8], argv: &[u8]) -> i64;
    /// `waitpid`: `EBUSY` while `pid` is alive.
    fn waitpid(&mut self, pid: u32) -> i64;
    fn kill(&mut self, pid: u32) -> i64;
    fn send(&mut self, pid: u32, message: &[u8]) -> i64;
    fn receive(&mut self, out: &mut [u8]) -> i64;
    /// Milliseconds since boot, negative when there is no clock.
    fn time(&mut self) -> i64;
    /// A line for the serial port.
    fn print(&mut self, line: &str);
    /// Take the menu's window off the screen, if it is there. While the menu
    /// is open the next paint brings it back, above every other window.
    fn close_menu(&mut self);
}

/// What was under a click.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    Strip(Hit),
    MenuRow(usize),
    Elsewhere,
}

/// When something was asked, in time and in turns of the programs.
#[derive(Clone, Copy)]
struct Since {
    ms: i64,
    turns: u32,
}

impl Since {
    /// Whether `limit_ms` are over at `now`.
    fn is_over(self, now: Since, limit_ms: i64) -> bool {
        let turns = now.turns.wrapping_sub(self.turns);
        let ms = if self.ms < 0 || now.ms < 0 {
            i64::from(turns) * TURN_MS
        } else {
            now.ms.saturating_sub(self.ms)
        };
        ms > limit_ms && turns >= MIN_TURNS
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Asked to show its window.
    Showing,
    Shown,
    /// Asked to hide its window.
    Hiding,
    /// Its tab is gone and its process is being ended.
    Ending,
}

/// The one program that has a window, or may have one at any moment. No other
/// is asked to show its own before this one's is gone.
#[derive(Clone, Copy)]
struct Screen {
    pid: u32,
    phase: Phase,
    /// The question is in the program's inbox. A full one is tried again.
    sent: bool,
    since: Since,
}

/// Why a process has no tab any more.
#[derive(Clone, Copy)]
enum Why {
    /// A person closed the tab.
    Closed,
    /// It did not answer in time.
    Silent,
    /// It could not start, for this errno.
    Refused(i64),
}

/// A process without a tab, until the kernel reports its end.
#[derive(Clone, Copy)]
struct Ending {
    pid: u32,
    name: Name,
    why: Why,
    since: Since,
    reported: bool,
}

/// How a program ended by itself.
#[derive(Clone, Copy)]
enum End {
    Exit(i64),
    /// It said before that it could not start, for this errno.
    Refused(i64),
}

impl End {
    /// A process reads its program itself, after `spawn_path` answered. If it
    /// cannot, it ends with the errno, and nobody has seen its window.
    fn of(tab: &Tab, code: i64) -> Self {
        if code < 0 && !tab.opened {
            End::Refused(code)
        } else {
            End::Exit(code)
        }
    }
}

type Ends = [Option<(u32, End)>; MAX_TABS];

pub struct Shell {
    /// Where the programs' windows go.
    client: Client,
    /// What the menu lists; empty while it is closed.
    programs: Programs,
    tabs: Tabs,
    screen: Option<Screen>,
    /// With the tabs, never more than [`MAX_TABS`].
    ending: [Option<Ending>; MAX_TABS],
    /// The program on the screen has used half of its time to answer.
    slow: bool,
    /// The row selected in the menu, while it is open.
    menu: Option<usize>,
    notice: Option<Notice>,
    inbox: Inbox<ToShell>,
    /// How many times the programs ran.
    turns: u32,
    next_id: u32,
    changed: bool,
}

impl Shell {
    pub fn new(client: Client) -> Self {
        Shell {
            client,
            programs: Programs::default(),
            tabs: Tabs::default(),
            screen: None,
            ending: [None; MAX_TABS],
            slow: false,
            menu: None,
            notice: None,
            inbox: Inbox::new(),
            turns: 0,
            next_id: 0,
            changed: true,
        }
    }

    pub fn tabs(&self) -> &Tabs {
        &self.tabs
    }

    pub fn programs(&self) -> &Programs {
        &self.programs
    }

    /// The selected row, while the menu is open.
    pub fn menu(&self) -> Option<usize> {
        self.menu
    }

    pub fn notice(&self) -> Option<Notice> {
        self.notice
    }

    /// What the person is waiting for.
    pub fn status(&self) -> Option<Status> {
        if self.slow
            && let Some(screen) = self.screen
            && let Some(tab) = self.tab_of(screen.pid)
        {
            return Some(Status::Slow(tab.name));
        }
        let active = self.tabs.active()?;
        (!active.opened).then_some(Status::Opening(active.name))
    }

    /// Whether the desktop has to be painted again; asking resets it. A new
    /// program starts only after that, so that the person sees first that it
    /// is opening.
    pub fn take_changed(&mut self) -> bool {
        core::mem::take(&mut self.changed)
    }

    /// The programs had a turn of the processor.
    pub fn programs_ran(&mut self) {
        self.turns = self.turns.wrapping_add(1);
    }

    /// The step of every turn: take what the programs answered, notice which
    /// ended or are late, and ask the next thing. It never waits.
    pub fn poll(&mut self, system: &mut impl System) {
        // The ends first, so that whatever a program sent before is in the
        // inbox.
        let mut ends: Ends = [None; MAX_TABS];
        for (end, tab) in ends.iter_mut().zip(self.tabs.iter()) {
            if let Some(pid) = tab.pid {
                let code = system.waitpid(pid);
                *end = (code != sys::EBUSY).then_some((pid, End::of(&tab, code)));
            }
        }
        let mut budget = INBOX_BUDGET;
        while let Some(message) = self
            .inbox
            .next_within(&mut budget, |out| system.receive(out))
        {
            self.answer(system, message, &mut ends);
        }
        for (pid, end) in ends.into_iter().flatten() {
            self.lose(system, pid, end);
        }
        self.reap(system);
        self.check_time(system);
        self.settle(system);
    }

    /// One key. The menu takes them all while it is open; Tab is always the
    /// shell's. The rest is for the active tab's program, also while its window
    /// is not back yet: the key goes to its inbox, behind the ones typed
    /// before. A program that is still opening takes none: Esc cancels it, and
    /// the others are dropped, because nobody saw what they would do.
    pub fn key(&mut self, system: &mut impl System, key: i64) {
        if let Some(selected) = self.menu {
            match launcher::key(key, selected, self.programs.len()) {
                Choice::Select(row) => self.select_row(row),
                Choice::Open(row) => self.open_row(system, row),
                Choice::Close => self.close_menu(system),
            }
        } else if let Some(tab) = self.tabs.active() {
            if key == sys::KEY_TAB {
                self.notice = None;
                self.tabs.activate_next();
                self.changed = true;
            } else if !tab.opened {
                if key == sys::KEY_ESC {
                    self.close(system, tab);
                }
            } else if let (Some(pid), Ok(key)) = (tab.pid, i32::try_from(key)) {
                send_key(system, tab.name, pid, key);
            }
        } else if let Some(row) = launcher::digit_row(key) {
            self.read_programs(system);
            self.open_row(system, row);
        }
    }

    /// The left button went down on `target`.
    pub fn press(&mut self, system: &mut impl System, target: Target) {
        let menu_was_open = self.menu.is_some();
        if let Target::MenuRow(row) = target {
            return self.open_row(system, row);
        }
        self.close_menu(system);
        match target {
            Target::Strip(Hit::Tab(index)) => {
                self.notice = None;
                self.tabs.activate(index);
                self.changed = true;
            }
            Target::Strip(Hit::Close(index)) => {
                if let Some(tab) = self.tabs.get(index) {
                    self.close(system, tab);
                }
            }
            Target::Strip(Hit::Plus) if !menu_was_open => self.open_menu(system),
            _ => {}
        }
    }

    /// The pointer is over a row of the menu, or a key moved the selection.
    /// Only the menu's own window changes, so this is not [`Self::take_changed`]'s.
    pub fn select_row(&mut self, row: usize) {
        if self.menu.is_some() {
            self.menu = Some(row);
        }
    }

    /// The menu's window could not be shown.
    pub fn menu_failed(&mut self, system: &mut impl System, errno: i64) {
        self.close_menu(system);
        self.notice = Some(Notice::NoMenu(errno));
    }

    fn read_programs(&mut self, system: &mut impl System) {
        let mut list = [0; sys::APP_LIST_CAP];
        let written = system.app_list(&mut list);
        self.programs = Programs::default();
        match usize::try_from(written) {
            Ok(written) => self.programs = Programs::parse(&list[..written.min(list.len())]),
            Err(_) => {
                self.notice = Some(Notice::NoMenu(written));
                self.changed = true;
            }
        }
    }

    fn open_menu(&mut self, system: &mut impl System) {
        self.notice = None;
        self.read_programs(system);
        let active = self.tabs.active().map(|tab| tab.name);
        let row = self.programs.iter().position(|name| Some(name) == active);
        self.menu = Some(row.unwrap_or(0));
        self.changed = true;
    }

    fn close_menu(&mut self, system: &mut impl System) {
        self.programs = Programs::default();
        if self.menu.take().is_some() {
            system.close_menu();
            self.changed = true;
        }
    }

    fn open_row(&mut self, system: &mut impl System, row: usize) {
        let name = self.programs.get(row);
        self.close_menu(system);
        if let Some(name) = name {
            self.open(system, name);
        }
    }

    /// Open `name` in a new tab, or go to the one it has. The tab is there at
    /// once; its program starts in a later [`Shell::poll`]. If it never shows
    /// its window, the tab goes and the one that was active comes back.
    pub fn open(&mut self, system: &mut impl System, name: Name) {
        self.notice = None;
        self.changed = true;
        if let Some(index) = self.tabs.position(|tab| tab.name == name) {
            self.tabs.activate(index);
            return;
        }
        // A process that is ending still has its place in the kernel.
        if self.tabs.len() + self.ending.iter().flatten().count() >= MAX_TABS {
            return self.refuse(system, name, sys::EAGAIN);
        }
        self.next_id = self.next_id.wrapping_add(1);
        self.tabs.open(Tab {
            id: self.next_id,
            name,
            pid: None,
            opened: false,
            from: self.tabs.active().map(|tab| tab.id),
        });
    }

    /// Close a tab at a person's request: it goes now, and so does the window,
    /// with the process. The kernel's report of the end comes later.
    fn close(&mut self, system: &mut impl System, tab: Tab) {
        self.expel(system, tab, Why::Closed);
    }

    /// Take out a tab and end its process, if it has one.
    fn expel(&mut self, system: &mut impl System, tab: Tab, why: Why) {
        self.remove(system, tab);
        self.notice = match why {
            Why::Closed => None,
            Why::Silent => Some(Notice::Silent(tab.name)),
            Why::Refused(errno) => Some(Notice::Refused(tab.name, errno)),
        };
        let Some(pid) = tab.pid else {
            return report(system, tab.name, why);
        };
        // Refused means that it has just ended.
        let _ = system.kill(pid);
        if let Some(screen) = &mut self.screen
            && screen.pid == pid
        {
            screen.phase = Phase::Ending;
        }
        let since = self.now(system);
        // There is a free one: every process had a tab, and together they are
        // at most as many as these.
        if let Some(slot) = self.ending.iter_mut().find(|slot| slot.is_none()) {
            *slot = Some(Ending {
                pid,
                name: tab.name,
                why,
                since,
                reported: false,
            });
        }
        self.reap(system);
    }

    /// Take a tab out. The menu hangs from the plus, which moves with the tabs,
    /// so it closes. One that never opened gives way to the tab it was opened
    /// from.
    fn remove(&mut self, system: &mut impl System, tab: Tab) {
        self.close_menu(system);
        self.changed = true;
        let was_active = self.tabs.active().is_some_and(|active| active.id == tab.id);
        if let Some(index) = self.tabs.position(|other| other.id == tab.id) {
            self.tabs.close(index);
        }
        if was_active
            && !tab.opened
            && let Some(from) = tab.from
            && let Some(index) = self.tabs.position(|other| other.id == from)
        {
            self.tabs.activate(index);
        }
    }

    /// Ask the kernel once for the processes that are ending.
    fn reap(&mut self, system: &mut impl System) {
        let now = self.now(system);
        for index in 0..self.ending.len() {
            let Some(mut ending) = self.ending[index] else {
                continue;
            };
            if system.waitpid(ending.pid) != sys::EBUSY {
                self.ending[index] = None;
                self.leave_screen(ending.pid);
                report(system, ending.name, ending.why);
            } else if !ending.reported && ending.since.is_over(now, REAP_MS) {
                // The others go on without it.
                ending.reported = true;
                self.ending[index] = Some(ending);
                self.leave_screen(ending.pid);
                let name = ending.name;
                print(system, format_args!("desktop: {name} did not end\n"));
            }
        }
    }

    /// A program's window is gone.
    fn leave_screen(&mut self, pid: u32) {
        if self.screen.is_some_and(|screen| screen.pid == pid) {
            self.screen = None;
        }
    }

    /// Take one message. It counts only if it answers what its sender was
    /// asked last; anything else is late, repeated or invented.
    fn answer(&mut self, system: &mut impl System, message: ToShell, ends: &mut Ends) {
        let pid = match message {
            ToShell::Shown { pid } | ToShell::Hidden { pid } | ToShell::Failed { pid, .. } => pid,
        };
        let Some(tab) = self.tab_of(pid) else {
            return;
        };
        let end = ends.iter_mut().flatten().find(|(ended, _)| *ended == pid);
        if let ToShell::Failed { errno, .. } = message {
            let errno = errno.into();
            match end {
                _ if tab.opened => {}
                Some((_, end)) => *end = End::Refused(errno),
                None => self.expel(system, tab, Why::Refused(errno)),
            }
            return;
        }
        let now = self.now(system);
        let Some(screen) = &mut self.screen else {
            return;
        };
        if end.is_some() || screen.pid != pid {
            return;
        }
        match (message, screen.phase) {
            // It may have been asked to hide since: it answers both, in order.
            (ToShell::Shown { .. }, Phase::Showing) if !screen.sent => {}
            (ToShell::Shown { .. }, Phase::Showing | Phase::Hiding) => {
                if screen.phase == Phase::Showing {
                    screen.phase = Phase::Shown;
                    if self.menu.is_some() {
                        // Its window is above the menu's, which has to be new.
                        system.close_menu();
                    }
                }
                if !tab.opened {
                    // Hiding, if it was asked to, has a time of its own.
                    screen.since = now;
                    self.tabs.update(tab.id, |tab| tab.opened = true);
                    self.changed = true;
                    let name = tab.name;
                    print(system, format_args!("desktop: opened {name}\n"));
                }
            }
            (ToShell::Hidden { .. }, Phase::Hiding) if screen.sent => self.screen = None,
            _ => {}
        }
    }

    /// End the program that has not answered in time, and say when one is slow.
    fn check_time(&mut self, system: &mut impl System) {
        let now = self.now(system);
        let mut slow = false;
        if let Some(screen) = self.screen
            && matches!(screen.phase, Phase::Showing | Phase::Hiding)
            && let Some(tab) = self.tab_of(screen.pid)
        {
            // Also when a person left it before: it answers both questions
            // once it has started.
            let limit_ms = if tab.opened { ANSWER_MS } else { OPEN_MS };
            if screen.since.is_over(now, limit_ms) {
                self.expel(system, tab, Why::Silent);
            } else {
                slow = screen.since.is_over(now, limit_ms / 2);
            }
        }
        if core::mem::replace(&mut self.slow, slow) != slow {
            self.changed = true;
        }
    }

    /// Ask for the next step towards the active tab's window alone on the
    /// screen.
    fn settle(&mut self, system: &mut impl System) {
        let wanted = self.tabs.active();
        if let Some(screen) = self.screen {
            let stays = wanted.is_some_and(|tab| tab.pid == Some(screen.pid));
            match screen.phase {
                Phase::Shown if !stays => self.ask(system, screen.pid, Phase::Hiding),
                // It never got the question, so there is no window.
                Phase::Showing if !stays && !screen.sent => self.screen = None,
                Phase::Showing if !stays => {
                    self.ask(system, screen.pid, Phase::Hiding);
                    // Leaving a program does not give it more time to open.
                    let opening = self.tab_of(screen.pid).is_some_and(|tab| !tab.opened);
                    if opening && let Some(hiding) = &mut self.screen {
                        hiding.since = screen.since;
                    }
                }
                Phase::Showing | Phase::Hiding if !screen.sent => self.send_question(system),
                _ => {}
            }
        }
        if self.screen.is_some() {
            return;
        }
        let Some(tab) = wanted else {
            return;
        };
        let pid = match tab.pid {
            Some(pid) => pid,
            // The person has to see first that it is opening.
            None if self.changed => return,
            None => match self.start(system, tab) {
                Some(pid) => pid,
                None => return,
            },
        };
        self.ask(system, pid, Phase::Showing);
    }

    /// Start a new tab's program. It reads itself from the disk, so this does
    /// not wait for that.
    fn start(&mut self, system: &mut impl System, tab: Tab) -> Option<u32> {
        let (path, argv) = (tab.name.path(), tab.name.argv());
        let spawned = system.spawn_path(path.as_str().as_bytes(), argv.as_str().as_bytes());
        match u32::try_from(spawned) {
            Ok(pid) if pid != 0 => {
                self.tabs.update(tab.id, |tab| tab.pid = Some(pid));
                Some(pid)
            }
            _ => {
                self.expel(system, tab, Why::Refused(spawned));
                None
            }
        }
    }

    fn ask(&mut self, system: &mut impl System, pid: u32, phase: Phase) {
        self.screen = Some(Screen {
            pid,
            phase,
            sent: false,
            since: self.now(system),
        });
        self.send_question(system);
    }

    fn send_question(&mut self, system: &mut impl System) {
        let client = self.client;
        if let Some(screen) = &mut self.screen {
            let pid = screen.pid;
            let question = match screen.phase {
                Phase::Showing => ToApp::Show { pid, client },
                _ => ToApp::Hide,
            };
            screen.sent = send(system, pid, question) >= 0;
        }
    }

    /// An open tab's program has ended by itself.
    fn lose(&mut self, system: &mut impl System, pid: u32, end: End) {
        self.leave_screen(pid);
        let Some(tab) = self.tab_of(pid) else {
            return;
        };
        self.remove(system, tab);
        let name = tab.name;
        match end {
            End::Refused(errno) => self.refuse(system, name, errno),
            End::Exit(0) => {
                self.notice = Some(Notice::Ended(name));
                print(system, format_args!("desktop: closed {name}\n"));
            }
            End::Exit(_) => {
                self.notice = Some(Notice::Crashed(name));
                print(system, format_args!("desktop: {name} crashed\n"));
            }
        }
    }

    fn refuse(&mut self, system: &mut impl System, name: Name, errno: i64) {
        self.notice = Some(Notice::Refused(name, errno));
        report(system, name, Why::Refused(errno));
    }

    fn tab_of(&self, pid: u32) -> Option<Tab> {
        self.tabs.iter().find(|tab| tab.pid == Some(pid))
    }

    fn now(&self, system: &mut impl System) -> Since {
        Since {
            ms: system.time(),
            turns: self.turns,
        }
    }
}

/// The line for a program that the shell ended or could not start. It comes
/// after the kernel gave its memory back.
fn report(system: &mut impl System, name: Name, why: Why) {
    match why {
        Why::Closed => print(system, format_args!("desktop: closed {name}\n")),
        Why::Silent => print(system, format_args!("desktop: {name} did not answer\n")),
        Why::Refused(errno) => print(
            system,
            format_args!("desktop: cannot open {name} errno={errno}\n"),
        ),
    }
}

fn send_key(system: &mut impl System, name: Name, pid: u32, key: i32) {
    let errno = send(system, pid, ToApp::Key(key));
    // Its inbox is full: it does not read, or has ended. The next question, or
    // the next poll, finds out which.
    if errno < 0 {
        print(
            system,
            format_args!("desktop: key for {name} dropped errno={errno}\n"),
        );
    }
}

/// One line in one write, so that nothing of the kernel's gets inside.
fn print(system: &mut impl System, line: core::fmt::Arguments<'_>) {
    system.print(Text::<80>::of(line).as_str());
}

fn send(system: &mut impl System, pid: u32, message: ToApp) -> i64 {
    system.send(pid, message.encode().as_bytes())
}

#[cfg(test)]
mod tests;
