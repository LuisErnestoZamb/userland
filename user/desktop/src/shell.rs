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
//!
//! There are no windows apart from the tabs. The settings are a tab too, at
//! most one, with the same place on the strip and the same way to switch and
//! close; only its content is the desktop's own, so it has no process.

use user_app::Text;
use user_app::protocol::{Client, Folder, Inbox, Message, ToApp, ToShell};
use user_gpui::tab_strip::{Hit, MAX_TABS};
use userlib as sys;

use crate::lang::Lang;
use crate::launcher::{self, Choice};
use crate::notice::{Notice, Status};
use crate::permission::{self, Button, Question};
use crate::programs::{Name, Programs, Row};
use crate::settings::{self, Section, Settings};
use crate::steps::{self, Steps};
use crate::system_menu::{PowerOffItem, SystemItem};
use crate::tabs::{Content, Tab, Tabs};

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

/// How often the kernel is asked for what the settings show: new lines of the
/// log, or the state of the SSH server.
const SETTINGS_MS: i64 = 500;
/// The same for what the system is doing.
const STEPS_MS: i64 = 500;

/// The system calls the shell needs, each answering like `userlib`'s.
pub trait System {
    fn app_list(&mut self, out: &mut [u8]) -> i64;
    fn spawn_path(&mut self, path: &[u8], argv: &[u8]) -> i64;
    /// Let `pid` use `root` and all below it until it ends.
    fn fs_grant(&mut self, pid: u32, root: &[u8]) -> i64;
    /// Is there a directory at `path`?
    fn has_folder(&mut self, path: &[u8]) -> bool;
    /// `waitpid`: `EBUSY` while `pid` is alive.
    fn waitpid(&mut self, pid: u32) -> i64;
    fn kill(&mut self, pid: u32) -> i64;
    fn send(&mut self, pid: u32, message: &[u8]) -> i64;
    fn receive(&mut self, out: &mut [u8]) -> i64;
    fn driver_info(&mut self, out: &mut [u8]) -> i64;
    fn steplog_read(&mut self, out: &mut [u8]) -> i64;
    fn driver_retry(&mut self) -> i64;
    /// Returns only if the computer is still on.
    fn power_off(&mut self) -> i64;
    fn sshd_state(&mut self, op: u64) -> i64;
    fn kernel_log_read(&mut self, seq: u64, out: &mut [u8]) -> i64;
    /// What [`System::save_language`] wrote last, also before this boot.
    fn load_language(&mut self, out: &mut [u8]) -> i64;
    fn save_language(&mut self, code: &[u8]) -> i64;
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
    Settings(settings::Hit),
    Permission(Button),
    /// The button of the panel that says what the system is doing.
    Retry,
    Elsewhere,
}

/// The menus. At most one is open.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuKind {
    /// The plus: what [`Shell::programs`] lists.
    Programs,
    /// The square at the top right: [`SystemItem::ALL`].
    System,
    /// In its place, before the computer is turned off: [`PowerOffItem::ALL`].
    PowerOff,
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
    /// The menu that is open, and the row selected in it.
    menu: Option<(MenuKind, usize)>,
    /// The page the menu of programs is on.
    page: usize,
    /// What the settings' tab shows. It outlives the tab.
    settings: Settings,
    /// When the settings asked the kernel, or `None` to ask at once.
    settings_read: Option<Since>,
    /// A program asks for a folder: see [`Self::question`].
    question: Option<Question>,
    /// What the system is doing, and when it was read.
    steps: Steps,
    steps_read: Option<Since>,
    notice: Option<Notice>,
    inbox: Inbox<ToShell>,
    /// How many times the programs ran.
    turns: u32,
    next_id: u32,
    /// The tab the left button went down on, for [`Self::drop_tab`]. Its id,
    /// because the others may close or move meanwhile.
    grabbed: Option<u32>,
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
            page: 0,
            settings: Settings::new(),
            settings_read: None,
            question: None,
            steps: Steps::default(),
            steps_read: None,
            notice: None,
            inbox: Inbox::new(),
            turns: 0,
            next_id: 0,
            grabbed: None,
            changed: true,
        }
    }

    /// Speak the language that the person chose at an earlier start.
    pub fn restore_language(&mut self, system: &mut impl System) {
        self.settings.restore_language(system);
        self.changed = true;
    }

    /// The language of every text.
    pub fn lang(&self) -> Lang {
        self.settings.language()
    }

    pub fn tabs(&self) -> &Tabs {
        &self.tabs
    }

    pub fn programs(&self) -> &Programs {
        &self.programs
    }

    /// The selected row, while a menu is open.
    pub fn menu(&self) -> Option<usize> {
        self.menu.map(|(_, row)| row)
    }

    /// Which menu is open.
    pub fn menu_kind(&self) -> Option<MenuKind> {
        self.menu.map(|(kind, _)| kind)
    }

    /// How many rows the open menu has now.
    pub fn menu_rows(&self) -> usize {
        match self.menu_kind() {
            Some(MenuKind::System) => SystemItem::ALL.len(),
            Some(MenuKind::PowerOff) => PowerOffItem::ALL.len(),
            _ => self.programs.rows(self.page),
        }
    }

    /// What the settings' tab shows, while it is the active one.
    pub fn settings(&self) -> Option<&Settings> {
        let active = self.tabs.active()?;
        (active.content == Content::Settings).then_some(&self.settings)
    }

    /// The question on the screen. It is there only while the tab of the program
    /// that asks is active, and no program shows its window meanwhile. It takes
    /// no key and no click until the program has hidden its own, which is above
    /// it and could say anything.
    pub fn question(&self) -> Option<Question> {
        let active = self.tabs.active().and_then(|tab| tab.pid);
        self.question
            .filter(|question| active == Some(question.pid))
    }

    pub fn steps(&self) -> &Steps {
        &self.steps
    }

    /// What a row of the menu of programs does.
    pub fn menu_row(&self, row: usize) -> Option<Row> {
        self.programs.row(self.page, row)
    }

    /// What the menu shows: which one it is, its page and the selected row.
    pub fn menu_view(&self) -> Option<(MenuKind, usize, usize)> {
        self.menu.map(|(kind, row)| (kind, self.page, row))
    }

    pub fn notice(&self) -> Option<Notice> {
        self.notice
    }

    /// What the person is waiting for.
    pub fn status(&self) -> Option<Status> {
        if self.slow
            && let Some(screen) = self.screen
            && let Some((_, name)) = self.program_of(screen.pid)
        {
            return Some(Status::Slow(name));
        }
        let opening = self.tabs.active().filter(|tab| !tab.opened)?;
        opening.program().map(Status::Opening)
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
        if self.question.is_some() && self.question().is_none() {
            // The person went somewhere else.
            self.answer_question(system, Button::No);
        }
        self.reap(system);
        self.check_time(system);
        self.settle(system);
        self.follow_settings(system);
        self.follow_steps(system);
    }

    /// One key. A menu takes them all while it is open, and so does the question
    /// about a folder; otherwise three are always the shell's: Tab goes to the
    /// next tab, and Ctrl+L and Ctrl+R move the active one a place to the left or
    /// to the right. Ctrl and an arrow cannot do it, because the kernel gives them
    /// the arrow's code, and Shift and an arrow select text. The programs use
    /// Ctrl with A, C, V and X, and Ctrl with H, I, J or M is another key's code.
    /// The rest is for the active tab. In the settings Esc closes it. A program gets its keys also
    /// while its window is not back yet: they go to its inbox, behind the ones
    /// typed before. A program that is still opening takes none: Esc cancels it, and
    /// the others are dropped, because nobody saw what they would do.
    pub fn key(&mut self, system: &mut impl System, key: i64) {
        if let Some((_, selected)) = self.menu {
            match launcher::key(key, selected, self.menu_rows()) {
                Choice::Select(row) => self.select_row(row),
                Choice::Open(row) => self.open_row(system, row),
                Choice::Close => self.close_menu(system),
            }
        } else if let Some(mut question) = self.question() {
            if self.screen.is_some() {
                return;
            }
            let pressed = question.key(key);
            self.question = Some(question);
            self.changed = true;
            if let Some(button) = pressed {
                self.answer_question(system, button);
            }
        } else if let Some(tab) = self.tabs.active() {
            if key == sys::KEY_TAB {
                self.notice = None;
                self.tabs.activate_next();
                self.changed = true;
            } else if key == sys::KEY_CTRL_L {
                self.changed |= self.tabs.move_left();
            } else if key == sys::KEY_CTRL_R {
                self.changed |= self.tabs.move_right();
            } else if tab.content == Content::Settings {
                if key == sys::KEY_ESC {
                    self.close(system, tab);
                } else {
                    let done = self.settings.key(system, key);
                    self.switched(done);
                    self.changed = true;
                }
            } else if !tab.opened {
                if key == sys::KEY_ESC {
                    self.close(system, tab);
                }
            } else if let (Some(name), Some(pid), Ok(key)) =
                (tab.program(), tab.pid, i32::try_from(key))
            {
                send_key(system, name, pid, key);
            }
        } else if let Some(row) = launcher::digit_row(key) {
            self.read_programs(system);
            self.open_row(system, row);
        }
    }

    /// The left button went down on `target`.
    pub fn press(&mut self, system: &mut impl System, target: Target) {
        self.grabbed = None;
        let menu_was_open = self.menu_kind();
        if let Target::MenuRow(row) = target {
            return self.open_row(system, row);
        }
        self.close_menu(system);
        match target {
            Target::Strip(Hit::Tab(index) | Hit::Page(index)) => {
                self.notice = None;
                self.tabs.activate(index);
                self.changed = true;
                if let Target::Strip(Hit::Tab(_)) = target {
                    self.grabbed = self.tabs.active().map(|tab| tab.id);
                }
            }
            Target::Strip(Hit::Close(index)) => {
                if let Some(tab) = self.tabs.get(index) {
                    self.close(system, tab);
                }
            }
            Target::Strip(Hit::Plus) if menu_was_open != Some(MenuKind::Programs) => {
                self.open_menu(system);
            }
            Target::Strip(Hit::System)
                if !matches!(menu_was_open, Some(MenuKind::System | MenuKind::PowerOff)) =>
            {
                self.notice = None;
                self.menu = Some((MenuKind::System, 0));
                self.changed = true;
            }
            // A click that closed a menu does nothing else.
            Target::Settings(hit) if menu_was_open.is_none() => self.press_settings(system, hit),
            Target::Permission(button) if menu_was_open.is_none() && self.screen.is_none() => {
                self.answer_question(system, button);
            }
            Target::Retry if menu_was_open.is_none() => self.retry(system),
            _ => {}
        }
    }

    /// The left button went up on `target` after a drag. The tab it went down on
    /// goes to the place of the tab there. An arrow stands for the tab it goes
    /// to, so a tab can leave its page, and the plus for the end of the strip.
    /// Anywhere else nothing moves.
    pub fn drop_tab(&mut self, target: Target) {
        let grabbed = self.grabbed.take();
        let Some(from) = grabbed.and_then(|id| self.tabs.position(|tab| tab.id == id)) else {
            return;
        };
        let to = match target {
            Target::Strip(Hit::Tab(index) | Hit::Close(index) | Hit::Page(index)) => index,
            Target::Strip(Hit::Plus) => self.tabs.len() - 1,
            _ => return,
        };
        self.changed |= self.tabs.move_to(from, to);
    }

    /// The pointer is over a row of the menu, or a key moved the selection.
    /// Only the menu's own window changes, so this is not [`Self::take_changed`]'s.
    pub fn select_row(&mut self, row: usize) {
        if let Some((_, selected)) = &mut self.menu {
            *selected = row;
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
        self.page = 0;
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
        let active = self.tabs.active().and_then(|tab| tab.program());
        let row = self.programs.iter().position(|name| Some(name) == active);
        let (page, row) = self.programs.place(row.unwrap_or(0));
        self.page = page;
        self.menu = Some((MenuKind::Programs, row));
        self.changed = true;
    }

    fn close_menu(&mut self, system: &mut impl System) {
        self.programs = Programs::default();
        self.page = 0;
        if self.menu.take().is_some() {
            system.close_menu();
            self.changed = true;
        }
    }

    fn open_row(&mut self, system: &mut impl System, row: usize) {
        match self.menu_kind() {
            Some(MenuKind::System) => return self.open_system_row(system, row),
            Some(MenuKind::PowerOff) => return self.answer_power_off(system, row),
            _ => {}
        }
        match self.menu_row(row) {
            Some(Row::More) => {
                self.page = (self.page + 1) % self.programs.pages();
                self.menu = Some((MenuKind::Programs, 0));
            }
            Some(Row::Open(name)) => {
                self.close_menu(system);
                self.open(system, name);
            }
            None => self.close_menu(system),
        }
    }

    fn open_system_row(&mut self, system: &mut impl System, row: usize) {
        if SystemItem::ALL.get(row) == Some(&SystemItem::PowerOff) {
            let safe = PowerOffItem::ALL.len() - 1;
            self.menu = Some((MenuKind::PowerOff, safe));
            return;
        }
        self.close_menu(system);
        match SystemItem::ALL.get(row) {
            Some(SystemItem::Settings) => self.open_settings(system),
            Some(item) => self.notice = Some(Notice::Unavailable(*item)),
            None => {}
        }
    }

    fn answer_power_off(&mut self, system: &mut impl System, row: usize) {
        match PowerOffItem::ALL.get(row) {
            Some(PowerOffItem::Question) => {}
            Some(PowerOffItem::Yes) => {
                self.close_menu(system);
                let errno = system.power_off();
                self.notice = Some(Notice::CannotPowerOff(errno));
            }
            Some(PowerOffItem::No) | None => self.close_menu(system),
        }
    }

    /// Open the settings in a new tab, or go to the one they have.
    fn open_settings(&mut self, system: &mut impl System) {
        self.notice = None;
        self.changed = true;
        // They have no process, so the ones that are ending do not count.
        if !self.go_to(Content::Settings) && !self.add_tab(Content::Settings) {
            self.notice = Some(Notice::NoRoomForSettings);
            return;
        }
        self.show_section(system, self.settings.section());
    }

    fn show_section(&mut self, system: &mut impl System, section: Section) {
        self.settings.show(system, section);
        self.settings_read = None;
    }

    fn press_settings(&mut self, system: &mut impl System, hit: settings::Hit) {
        self.changed = true;
        match hit {
            settings::Hit::Section(section) => self.show_section(system, section),
            settings::Hit::Switch => {
                let done = self.settings.toggle(system);
                self.switched(done);
            }
            settings::Hit::Language(language) => {
                let done = self.settings.choose_language(system, language);
                self.switched(done);
            }
        }
    }

    /// A switch may have moved in the settings.
    fn switched(&mut self, done: Result<(), Notice>) {
        if let Err(notice) = done {
            self.notice = Some(notice);
        } else if let Some(Notice::CannotSwitchSsh(_) | Notice::CannotSaveLanguage(_)) = self.notice
        {
            self.notice = None;
        }
        self.settings_read = None;
    }

    /// Ask for what the settings show, while it is in sight. The log only once
    /// the person turned it on.
    fn follow_settings(&mut self, system: &mut impl System) {
        if !self.settings().is_some_and(Settings::is_live) {
            return;
        }
        let now = self.now(system);
        if self
            .settings_read
            .is_some_and(|last| !last.is_over(now, SETTINGS_MS))
        {
            return;
        }
        self.settings_read = Some(now);
        self.changed |= self.settings.refresh(system);
    }

    /// Read what the system is doing, whatever is on the screen: the panel is
    /// always in sight.
    fn follow_steps(&mut self, system: &mut impl System) {
        let now = self.now(system);
        if self
            .steps_read
            .is_some_and(|last| !last.is_over(now, STEPS_MS))
        {
            return;
        }
        self.steps_read = Some(now);
        let mut log = [0; steps::LOG_BYTES];
        // An error leaves nothing to show.
        let written = usize::try_from(system.steplog_read(&mut log)).unwrap_or(0);
        let steps = Steps::parse(&log[..written.min(log.len())]);
        if steps != self.steps {
            self.steps = steps;
            self.changed = true;
            if self.notice == Some(Notice::Retrying) {
                // The panel says how it goes.
                self.notice = None;
            }
        }
    }

    fn retry(&mut self, system: &mut impl System) {
        self.notice = Some(if system.driver_retry() == 0 {
            Notice::Retrying
        } else {
            Notice::CannotRetry
        });
        // The notice stays in sight for one period at least.
        self.steps_read = Some(self.now(system));
        self.changed = true;
    }

    /// Open `name` in a new tab, or go to the one it has. The tab is there at
    /// once; its program starts in a later [`Shell::poll`]. If it never shows
    /// its window, the tab goes and the one that was active comes back.
    pub fn open(&mut self, system: &mut impl System, name: Name) {
        self.notice = None;
        self.changed = true;
        if self.go_to(Content::Program(name)) {
            return;
        }
        // A process that is ending still has its place in the kernel.
        if self.tabs.len() + self.ending.iter().flatten().count() >= MAX_TABS {
            return self.refuse(system, name, sys::EAGAIN);
        }
        self.add_tab(Content::Program(name));
    }

    /// Activate the tab with this content. False when there is none.
    fn go_to(&mut self, content: Content) -> bool {
        let index = self.tabs.position(|tab| tab.content == content);
        index.is_some_and(|index| self.tabs.activate(index))
    }

    /// Add a tab and activate it. False when the strip has no room.
    fn add_tab(&mut self, content: Content) -> bool {
        self.next_id = self.next_id.wrapping_add(1);
        self.tabs.open(Tab {
            id: self.next_id,
            content,
            pid: None,
            opened: content == Content::Settings,
            from: self.tabs.active().map(|tab| tab.id),
        })
    }

    /// Close a tab at a person's request: it goes now, and so does the window,
    /// with the process. The kernel's report of the end comes later.
    fn close(&mut self, system: &mut impl System, tab: Tab) {
        self.expel(system, tab, Why::Closed);
    }

    /// Take out a tab and end its process, if it has one.
    fn expel(&mut self, system: &mut impl System, tab: Tab, why: Why) {
        self.remove(system, tab);
        self.notice = None;
        let Some(name) = tab.program() else {
            return;
        };
        match why {
            Why::Closed => {}
            Why::Silent => self.notice = Some(Notice::Silent(name)),
            Why::Refused(errno) => self.notice = Some(Notice::Refused(name, errno)),
        }
        let Some(pid) = tab.pid else {
            return report(system, name, why);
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
                name,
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
            ToShell::Shown { pid }
            | ToShell::Hidden { pid }
            | ToShell::Failed { pid, .. }
            | ToShell::Ask { pid, .. } => pid,
        };
        let Some((tab, name)) = self.program_of(pid) else {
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
        if let ToShell::Ask { folder, .. } = message {
            if end.is_none() {
                self.ask_person(system, name, pid, folder);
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
                    print(system, format_args!("desktop: opened {name}\n"));
                }
            }
            (ToShell::Hidden { .. }, Phase::Hiding) if screen.sent => self.screen = None,
            _ => {}
        }
    }

    /// Put the question on the screen. Only the program that the person looks at
    /// can ask, one question at a time.
    fn ask_person(&mut self, system: &mut impl System, name: Name, pid: u32, folder: Folder) {
        let looked_at = self
            .screen
            .is_some_and(|screen| screen.pid == pid && screen.phase == Phase::Shown);
        if !looked_at || self.question.is_some() {
            return tell(system, pid, folder, 0, sys::EAGAIN);
        }
        let mut places = (0..).zip(folder.places());
        let Some((place, _)) = places.find(|(_, path)| system.has_folder(path.as_bytes())) else {
            return tell(system, pid, folder, 0, sys::ENOENT);
        };
        self.question = Some(Question {
            pid,
            name,
            folder,
            place,
            selected: Button::No,
        });
        self.changed = true;
        let title = permission::title(Lang::English, folder);
        print(system, format_args!("desktop: {name} asks for {title}\n"));
    }

    fn answer_question(&mut self, system: &mut impl System, button: Button) {
        if !button.is_available() {
            return;
        }
        let Some(question) = self.question.take() else {
            return;
        };
        self.changed = true;
        let Question {
            pid,
            name,
            folder,
            place,
            ..
        } = question;
        let path = folder.places()[usize::from(place)];
        let errno = match button {
            Button::Once => system.fs_grant(pid, path.as_bytes()),
            _ => sys::EPERM,
        };
        print(
            system,
            format_args!("desktop: {name} and {path}: errno={errno}\n"),
        );
        tell(system, pid, folder, place, errno);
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
        let covered = self.question().is_some();
        let active = self.tabs.active().filter(|_| !covered);
        // Behind the settings no program shows its window.
        let wanted = active.and_then(|tab| Some((tab, tab.program()?)));
        if let Some(screen) = self.screen {
            let stays = wanted.is_some_and(|(tab, _)| tab.pid == Some(screen.pid));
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
        let Some((tab, name)) = wanted else {
            return;
        };
        let pid = match tab.pid {
            Some(pid) => pid,
            // The person has to see first that it is opening.
            None if self.changed => return,
            None => match self.start(system, tab, name) {
                Some(pid) => pid,
                None => return,
            },
        };
        self.ask(system, pid, Phase::Showing);
    }

    /// Start a new tab's program, with its own files and no other. It reads
    /// itself from the disk, so this does not wait for that; the kernel lets it
    /// run once it has its files.
    fn start(&mut self, system: &mut impl System, tab: Tab, name: Name) -> Option<u32> {
        let (path, argv) = (name.path(), name.argv());
        let spawned = system.spawn_path(path.as_str().as_bytes(), argv.as_str().as_bytes());
        match u32::try_from(spawned) {
            Ok(pid) if pid != 0 => {
                self.tabs.update(tab.id, |tab| tab.pid = Some(pid));
                let errno = system.fs_grant(pid, name.own_files().as_str().as_bytes());
                // One that has already ended is for the next poll.
                if errno == 0 || errno == sys::EINVAL {
                    return Some(pid);
                }
                let pid = Some(pid);
                self.expel(system, Tab { pid, ..tab }, Why::Refused(errno));
                None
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
        let Some((tab, name)) = self.program_of(pid) else {
            return;
        };
        self.remove(system, tab);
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

    /// The tab of a process, and the name of its program.
    fn program_of(&self, pid: u32) -> Option<(Tab, Name)> {
        let tab = self.tab_of(pid)?;
        Some((tab, tab.program()?))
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

/// Answer a program that asked for a folder. One whose inbox is full does not
/// find out.
fn tell(system: &mut impl System, pid: u32, folder: Folder, place: u8, errno: i64) {
    let answer = ToApp::Folder {
        folder,
        place,
        errno: errno as i32,
    };
    let _ = send(system, pid, answer);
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
