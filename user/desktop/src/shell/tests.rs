//! The shell against programs that behave and programs that do not. The fake
//! desk takes turns like the binary's main loop, and checks after each what
//! must hold whatever the programs and the person do: at most one of their
//! windows is on the screen, none covers the menu, and every process has a tab
//! or is being ended. No call of the shell lets the programs run, so a test
//! that passes also shows that no call waits for them.

use super::*;
use crate::settings::Ssh;

/// How a fake program behaves.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Behaviour {
    Good,
    /// Sends `f` and exits 0.
    Fails(i32),
    /// Exits with this code instead of its first window.
    EndsAtStart(i64),
    /// Reads nothing.
    Deaf,
    /// Shows once; then does not hide, or ends when asked to.
    KeepsWindow,
    EndsOnHide(i64),
    /// Hides, and does not show again.
    ShowsOnce,
}

struct Program {
    pid: u32,
    name: String,
    behaviour: Behaviour,
    inbox: Vec<u8>,
    keys: Vec<i32>,
    shown: bool,
    shows: u32,
    code: Option<i64>,
    /// Killed, and this many turns from its end.
    dying: Option<u32>,
    reaped: bool,
    /// What it may use, and the answers to its questions.
    roots: Vec<String>,
    answers: Vec<(u8, i32)>,
}

struct Machine {
    list: Vec<u8>,
    behaviours: Vec<(&'static str, Behaviour)>,
    /// What the next spawns answer instead of a pid.
    spawn_errno: Option<i64>,
    programs: Vec<Program>,
    inbox: Vec<u8>,
    clock: i64,
    step_ms: i64,
    /// Turns a killed process still takes to end; its window stays that long.
    dying_turns: u32,
    menu_window: bool,
    /// A program's window came after the menu's, which is still the same.
    menu_covered: bool,
    /// What the last paint said the person is waiting for.
    painted: Option<Status>,
    log: Vec<String>,
    list_errno: Option<i64>,
    /// How many times the list of programs was read.
    lists: u32,
    /// How many records the kernel's log has, and how often it was asked.
    log_records: u64,
    log_reads: u32,
    /// What the kernel says about the SSH server, what it was asked to do, and
    /// the answer to that.
    ssh: i64,
    ssh_asked: Vec<u64>,
    ssh_answer: i64,
    power_offs: u32,
    /// What the system did, how often it was asked, and the answer to a retry.
    steps: &'static str,
    step_reads: u32,
    retry: i64,
    retries: u32,
    /// What the next grants answer, and the folders on the disk.
    grant_errno: Option<i64>,
    folders: Vec<&'static str>,
    /// The saved language, how often it was saved, and the answer to that.
    language: Option<Vec<u8>>,
    language_saves: u32,
    language_errno: i64,
}

impl Machine {
    fn new(behaviours: &[(&'static str, Behaviour)]) -> Self {
        let list = behaviours
            .iter()
            .flat_map(|(name, _)| [name, "\n"].concat().into_bytes());
        Machine {
            list: list.collect(),
            behaviours: behaviours.to_vec(),
            spawn_errno: None,
            programs: Vec::new(),
            inbox: Vec::new(),
            clock: 1_000,
            step_ms: 10,
            dying_turns: 0,
            menu_window: false,
            menu_covered: false,
            painted: None,
            log: Vec::new(),
            list_errno: None,
            lists: 0,
            log_records: 0,
            log_reads: 0,
            ssh: sys::SSHD_NOT_INSTALLED,
            ssh_asked: Vec::new(),
            ssh_answer: 0,
            power_offs: 0,
            steps: "",
            step_reads: 0,
            retry: 0,
            retries: 0,
            grant_errno: None,
            folders: vec!["/DOC"],
            language: None,
            language_saves: 0,
            language_errno: 0,
        }
    }

    fn program(&mut self, name: &str) -> &mut Program {
        let found = self.programs.iter_mut().rfind(|p| p.name == name);
        found.expect("the program was started")
    }

    fn end(&mut self, name: &str, code: i64) {
        let program = self.program(name);
        program.code = Some(code);
        program.shown = false;
    }

    fn on_screen(&self) -> Vec<&str> {
        let shown = self.programs.iter().filter(|p| p.shown);
        shown.map(|p| p.name.as_str()).collect()
    }

    fn take_log(&mut self) -> Vec<String> {
        core::mem::take(&mut self.log)
    }

    /// Every program reads its inbox once.
    fn run_programs(&mut self) {
        for program in &mut self.programs {
            if let Some(turns) = &mut program.dying {
                *turns = turns.saturating_sub(1);
                if *turns == 0 && program.code.is_none() {
                    program.code = Some(0);
                    program.shown = false;
                }
                continue;
            }
            if program.code.is_some() || program.behaviour == Behaviour::Deaf {
                continue;
            }
            let bytes = core::mem::take(&mut program.inbox);
            let mut left = bytes.as_slice();
            let mut inbox = Inbox::<ToApp>::new();
            while let Some(message) = inbox.next(|out| {
                let count = out.len().min(left.len());
                out[..count].copy_from_slice(&left[..count]);
                left = &left[count..];
                count as i64
            }) {
                let pid = program.pid;
                let answer = match (message, program.behaviour) {
                    (ToApp::Key(key), _) => {
                        program.keys.push(key);
                        continue;
                    }
                    (ToApp::Folder { place, errno, .. }, _) => {
                        program.answers.push((place, errno));
                        continue;
                    }
                    (ToApp::Show { .. }, Behaviour::Fails(errno)) => {
                        program.code = Some(0);
                        ToShell::Failed { pid, errno }
                    }
                    (ToApp::Show { .. }, Behaviour::EndsAtStart(code)) => {
                        program.code = Some(code);
                        break;
                    }
                    (ToApp::Show { .. }, Behaviour::ShowsOnce) if program.shows > 0 => continue,
                    (ToApp::Show { pid: own, client }, _) => {
                        assert_eq!((own, client), (pid, CLIENT));
                        // Above every other window, the menu's too.
                        self.menu_covered |= self.menu_window;
                        program.shown = true;
                        program.shows += 1;
                        ToShell::Shown { pid }
                    }
                    (ToApp::Hide, Behaviour::KeepsWindow) => continue,
                    (ToApp::Hide, Behaviour::EndsOnHide(code)) => {
                        program.code = Some(code);
                        program.shown = false;
                        break;
                    }
                    (ToApp::Hide, _) => {
                        program.shown = false;
                        ToShell::Hidden { pid }
                    }
                };
                self.inbox.extend(answer.encode().as_bytes());
                if program.code.is_some() {
                    break;
                }
            }
        }
        assert!(self.on_screen().len() <= 1, "{:?}", self.on_screen());
    }
}

impl System for Machine {
    fn app_list(&mut self, out: &mut [u8]) -> i64 {
        self.lists += 1;
        if let Some(errno) = self.list_errno {
            return errno;
        }
        out[..self.list.len()].copy_from_slice(&self.list);
        self.list.len() as i64
    }

    fn spawn_path(&mut self, path: &[u8], argv: &[u8]) -> i64 {
        if let Some(errno) = self.spawn_errno {
            return errno;
        }
        let path = core::str::from_utf8(path).unwrap();
        let name = path
            .strip_prefix("/APPS/")
            .unwrap()
            .strip_suffix(".ELF")
            .unwrap();
        assert_eq!(argv, [name, "\0"].concat().as_bytes());
        let opening = Status::Opening(named(name));
        assert_eq!(self.painted, Some(opening), "painted before the call");
        let known = self.behaviours.iter().find(|(known, _)| *known == name);
        let pid = 0x100 + self.programs.len() as u32;
        self.programs.push(Program {
            pid,
            name: name.into(),
            behaviour: known.unwrap().1,
            inbox: Vec::new(),
            keys: Vec::new(),
            shown: false,
            shows: 0,
            code: None,
            dying: None,
            reaped: false,
            roots: Vec::new(),
            answers: Vec::new(),
        });
        pid.into()
    }

    fn fs_grant(&mut self, pid: u32, root: &[u8]) -> i64 {
        let root = core::str::from_utf8(root).unwrap();
        if let Some(errno) = self.grant_errno {
            return errno;
        }
        let program = self.programs.iter_mut().find(|p| p.pid == pid).unwrap();
        if program.code.is_some() {
            return sys::EINVAL;
        }
        program.roots.push(root.into());
        0
    }

    fn has_folder(&mut self, path: &[u8]) -> bool {
        self.folders.iter().any(|folder| folder.as_bytes() == path)
    }

    fn waitpid(&mut self, pid: u32) -> i64 {
        let program = self.programs.iter_mut().find(|p| p.pid == pid).unwrap();
        assert!(!program.reaped, "waited for {} after its end", program.name);
        match program.code {
            Some(code) => {
                program.reaped = true;
                code
            }
            None => sys::EBUSY,
        }
    }

    fn kill(&mut self, pid: u32) -> i64 {
        let program = self.programs.iter_mut().find(|p| p.pid == pid).unwrap();
        if program.code.is_some() || program.dying.is_some() {
            return sys::EPERM;
        }
        if self.dying_turns > 0 {
            program.dying = Some(self.dying_turns);
        } else {
            program.code = Some(0);
            program.shown = false;
        }
        0
    }

    fn send(&mut self, pid: u32, message: &[u8]) -> i64 {
        let program = self.programs.iter_mut().find(|p| p.pid == pid).unwrap();
        if program.code.is_some() || program.inbox.len() + message.len() > sys::IPC_CAP {
            return sys::EPERM;
        }
        program.inbox.extend(message);
        message.len() as i64
    }

    fn receive(&mut self, out: &mut [u8]) -> i64 {
        let count = out.len().min(self.inbox.len());
        out[..count].copy_from_slice(&self.inbox[..count]);
        self.inbox.drain(..count);
        count as i64
    }

    fn driver_info(&mut self, out: &mut [u8]) -> i64 {
        out[12] = 3;
        sys::DRIVER_INFO_ENTRY_SIZE as i64
    }

    fn power_off(&mut self) -> i64 {
        self.power_offs += 1;
        sys::EIO
    }

    fn sshd_state(&mut self, op: u64) -> i64 {
        if op == sys::SSHD_QUERY {
            return self.ssh;
        }
        self.ssh_asked.push(op);
        if self.ssh_answer == 0 {
            self.ssh = i64::from(op == sys::SSHD_ENABLE);
        }
        self.ssh_answer
    }

    /// Ten lines at a time.
    fn kernel_log_read(&mut self, seq: u64, out: &mut [u8]) -> i64 {
        self.log_reads += 1;
        let mut written = 0;
        for number in (seq + 1..=self.log_records).take(10) {
            out[written..][..8].copy_from_slice(&number.to_le_bytes());
            out[written + 8..][..2].copy_from_slice(&[1, b'x']);
            written += 10;
        }
        written as i64
    }

    fn steplog_read(&mut self, out: &mut [u8]) -> i64 {
        self.step_reads += 1;
        out[..self.steps.len()].copy_from_slice(self.steps.as_bytes());
        self.steps.len() as i64
    }

    fn driver_retry(&mut self) -> i64 {
        self.retries += 1;
        self.retry
    }

    fn load_language(&mut self, out: &mut [u8]) -> i64 {
        let Some(code) = &self.language else {
            return sys::ENOENT;
        };
        let count = out.len().min(code.len());
        out[..count].copy_from_slice(&code[..count]);
        count as i64
    }

    fn save_language(&mut self, code: &[u8]) -> i64 {
        self.language_saves += 1;
        if self.language_errno == 0 {
            self.language = Some(code.into());
        }
        self.language_errno
    }

    fn time(&mut self) -> i64 {
        self.clock
    }

    fn print(&mut self, line: &str) {
        self.log
            .push(line.strip_suffix('\n').expect("one whole line").into());
    }

    fn close_menu(&mut self) {
        self.menu_window = false;
        self.menu_covered = false;
    }
}

const CLIENT: Client = Client {
    x: 4,
    y: 70,
    width: 1272,
    height: 726,
};
use Behaviour::*;

struct Desk {
    machine: Machine,
    shell: Shell,
}

impl Desk {
    fn new(behaviours: &[(&'static str, Behaviour)]) -> Self {
        Desk {
            machine: Machine::new(behaviours),
            shell: Shell::new(CLIENT),
        }
    }

    /// One turn of the main loop without input: step, paint, programs.
    fn turn(&mut self) {
        self.shell.poll(&mut self.machine);
        if self.shell.take_changed() {
            self.machine.painted = self.shell.status();
        }
        self.machine.menu_window = self.shell.menu().is_some();
        if self.machine.clock >= 0 {
            self.machine.clock += self.machine.step_ms;
        }
        self.machine.run_programs();
        self.shell.programs_ran();
        self.check_always();
    }

    fn turns(&mut self, count: u32) {
        for _ in 0..count {
            self.turn();
        }
    }

    /// Turns until there is nothing to wait for.
    fn rest(&mut self) {
        for _ in 0..2_000 {
            self.turn();
            let done = match (self.shell.tabs().active(), self.shell.screen) {
                (None, None) => true,
                (Some(tab), None) => tab.content == Content::Settings,
                (Some(tab), Some(screen)) => {
                    screen.phase == Phase::Shown && tab.pid == Some(screen.pid)
                }
                _ => false,
            };
            if done && self.shell.ending.iter().all(Option::is_none) {
                return self.check();
            }
        }
        panic!("the shell never comes to rest");
    }

    /// Ask for a program, and nothing else yet.
    fn ask(&mut self, name: &str) {
        self.shell.open(&mut self.machine, named(name));
        self.check_always();
    }

    /// Without the end of what it causes.
    fn type_key(&mut self, key: i64) {
        self.shell.key(&mut self.machine, key);
        self.check_always();
    }

    fn click(&mut self, target: Target) {
        self.shell.press(&mut self.machine, target);
        self.check_always();
    }

    fn open(&mut self, name: &str) {
        self.ask(name);
        self.rest();
    }

    fn key(&mut self, key: i64) {
        self.type_key(key);
        self.rest();
    }

    fn press(&mut self, target: Target) {
        self.click(target);
        self.rest();
    }

    fn poll(&mut self) {
        self.rest();
    }

    fn check_always(&self) {
        assert!(self.machine.on_screen().len() <= 1);
        for program in &self.machine.programs {
            let has_tab = self.shell.tab_of(program.pid).is_some();
            let mut ending = self.shell.ending.iter().flatten();
            let is_ending = ending.any(|ending| ending.pid == program.pid);
            assert!(!(has_tab && is_ending), "{}", program.name);
            assert_eq!(has_tab || is_ending, !program.reaped, "{}", program.name);
        }
    }

    /// At rest: the program of the active tab is on the screen, or none while
    /// that tab is the settings'; every other process is either a tab's or ended, and the menu is not covered.
    fn check(&self) {
        let active = self.shell.tabs().active().and_then(|tab| tab.program());
        let active = active.map(|name| name.to_string());
        assert_eq!(self.machine.on_screen(), Vec::from_iter(active.as_deref()));
        for program in &self.machine.programs {
            let has_tab = self.shell.tab_of(program.pid).is_some();
            assert_eq!(has_tab, !program.reaped, "{}", program.name);
        }
        assert_eq!(self.machine.menu_window, self.shell.menu().is_some());
        assert!(!self.machine.menu_covered);
        assert_eq!(self.shell.status(), None);
    }

    fn tabs(&self) -> Vec<String> {
        self.shell.tabs().iter().map(called).collect()
    }

    fn active(&self) -> Option<String> {
        self.shell.tabs().active().map(called)
    }

    /// Nothing the bad program did reaches the others.
    fn still_works(&mut self) {
        self.machine.take_log();
        self.open("A");
        self.key(b'k'.into());
        self.machine.run_programs();
        assert_eq!(self.machine.program("A").keys.last(), Some(&b'k'.into()));
        assert_eq!(self.shell.notice(), None);
    }
}

/// No program can be called like the settings' tab.
const SETTINGS: &str = "(settings)";

fn called(tab: Tab) -> String {
    tab.program()
        .map_or(SETTINGS.into(), |name| name.to_string())
}

/// `P` and each number.
fn names(numbers: impl Iterator<Item = usize>) -> Vec<&'static str> {
    numbers.map(|n| &*format!("P{n}").leak()).collect()
}

fn good(names: &[&'static str]) -> Vec<(&'static str, Behaviour)> {
    names.iter().map(|name| (*name, Good)).collect()
}

fn named(name: &str) -> Name {
    Name::parse(name.as_bytes()).unwrap()
}

#[test]
fn starts_without_tabs_or_processes() {
    let mut desk = Desk::new(&[("A", Good)]);
    assert!(desk.shell.take_changed() && !desk.shell.take_changed());
    desk.turns(100);
    // On the home screen neither Esc nor Tab nor a letter does anything.
    for key in [sys::KEY_ESC, sys::KEY_TAB, sys::KEY_ENTER, b'a'.into()] {
        desk.key(key);
    }
    assert_eq!(desk.machine.lists, 0, "nobody asked for the programs yet");
    desk.key(b'2'.into());
    assert_eq!(desk.machine.lists, 1);
    assert!(desk.machine.programs.is_empty() && desk.machine.log.is_empty());
}

#[test]
fn tabs_open_in_order_and_one_program_has_one_tab() {
    let mut desk = Desk::new(&[("A", Good), ("B", Good), ("C", Good)]);
    for name in ["C", "A", "B"] {
        desk.open(name);
    }
    assert_eq!(desk.tabs(), ["C", "A", "B"]);
    assert_eq!(
        desk.machine.take_log(),
        [
            "desktop: opened C",
            "desktop: opened A",
            "desktop: opened B"
        ]
    );
    desk.open("C");
    assert_eq!(
        (desk.tabs().len(), desk.active().as_deref()),
        (3, Some("C"))
    );
    assert_eq!(desk.machine.programs.len(), 3);
    desk.key(sys::KEY_TAB);
    assert_eq!(desk.active().as_deref(), Some("A"));
    desk.press(Target::Strip(Hit::Tab(2)));
    assert_eq!(desk.active().as_deref(), Some("B"));
    desk.key(sys::KEY_TAB);
    assert_eq!(desk.active().as_deref(), Some("C"));
    assert!(desk.machine.log.is_empty());
}

#[test]
fn keys_go_to_the_program_on_the_screen_except_tab() {
    let mut desk = Desk::new(&[("A", Good), ("B", Good)]);
    desk.open("A");
    desk.open("B");
    let keys = [sys::KEY_ESC, b'1'.into(), sys::KEY_ENTER, sys::KEY_PGDN];
    for key in keys {
        desk.key(key);
    }
    desk.key(sys::KEY_TAB);
    desk.key(b'a'.into());
    desk.machine.run_programs();
    assert_eq!(desk.machine.program("B").keys, keys.map(|key| key as i32));
    assert_eq!(desk.machine.program("A").keys, [i32::from(b'a')]);
}

#[test]
fn two_keys_move_the_active_tab_and_reach_no_program() {
    let mut desk = Desk::new(&good(&["A", "B", "C"]));
    // Without tabs they do nothing.
    desk.key(sys::KEY_CTRL_L);
    desk.key(sys::KEY_CTRL_R);
    for name in ["A", "B", "C"] {
        desk.open(name);
    }
    desk.shell.take_changed();
    desk.type_key(sys::KEY_CTRL_R);
    assert!(!desk.shell.take_changed(), "it is the last one already");
    desk.type_key(sys::KEY_CTRL_L);
    assert!(desk.shell.take_changed());
    assert_eq!(desk.tabs(), ["A", "C", "B"]);
    desk.key(sys::KEY_CTRL_L);
    desk.key(sys::KEY_CTRL_L);
    assert_eq!(desk.tabs(), ["C", "A", "B"]);
    assert_eq!(desk.active().as_deref(), Some("C"));
    desk.key(sys::KEY_CTRL_R);
    assert_eq!(desk.tabs(), ["A", "C", "B"]);
    // The Tab key and the clicks follow the order in sight.
    desk.key(sys::KEY_TAB);
    assert_eq!(desk.active().as_deref(), Some("B"));
    desk.press(Target::Strip(Hit::Tab(1)));
    assert_eq!(desk.active().as_deref(), Some("C"));
    // Closed and opened again, it goes last.
    desk.press(Target::Strip(Hit::Close(0)));
    desk.open("A");
    assert_eq!(desk.tabs(), ["C", "B", "A"]);
    // The settings move too, and a menu keeps the keys for itself.
    open_settings(&mut desk);
    desk.key(sys::KEY_CTRL_L);
    assert_eq!(desk.tabs(), ["C", "B", SETTINGS, "A"]);
    desk.click(Target::Strip(Hit::Plus));
    desk.type_key(sys::KEY_CTRL_L);
    assert_eq!(desk.tabs(), ["C", "B", SETTINGS, "A"]);
    assert!(desk.machine.programs.iter().all(|p| p.keys.is_empty()));
}

#[test]
fn a_dragged_tab_goes_where_it_is_dropped() {
    let mut desk = Desk::new(&good(&["A", "B", "C", "D"]));
    for name in ["A", "B", "C", "D"] {
        desk.open(name);
    }
    let mut drag = |from, to, expected: [&str; 4]| {
        desk.click(from);
        desk.shell.drop_tab(to);
        desk.rest();
        assert_eq!(desk.tabs(), expected, "{from:?} to {to:?}");
        desk.active().unwrap()
    };
    let strip = Target::Strip;
    let (tab, close) = (|at| strip(Hit::Tab(at)), |at| strip(Hit::Close(at)));
    assert_eq!(drag(tab(0), tab(2), ["B", "C", "A", "D"]), "A");
    assert_eq!(drag(tab(3), close(0), ["D", "B", "C", "A"]), "D");
    assert_eq!(drag(tab(1), strip(Hit::Plus), ["D", "C", "A", "B"]), "B");
    assert_eq!(drag(tab(0), strip(Hit::Page(3)), ["C", "A", "B", "D"]), "D");
    // Only a tab can be dragged, and only along the strip.
    for (from, to) in [
        (tab(1), tab(1)),
        (tab(1), Target::Elsewhere),
        (tab(1), strip(Hit::System)),
        (strip(Hit::Page(1)), tab(3)),
        (Target::Elsewhere, tab(3)),
    ] {
        drag(from, to, ["C", "A", "B", "D"]);
    }
    // One drop for each press.
    desk.shell.drop_tab(tab(0));
    assert_eq!(desk.tabs(), ["C", "A", "B", "D"]);
}

/// The strip changes under a tab while it is dragged.
#[test]
fn a_dragged_tab_is_the_same_one_after_another_closes() {
    let mut desk = Desk::new(&good(&["A", "B", "C", "D"]));
    for name in ["A", "B", "C", "D"] {
        desk.open(name);
    }
    desk.press(Target::Strip(Hit::Tab(1)));
    desk.machine.end("A", 1);
    desk.rest();
    desk.shell.drop_tab(Target::Strip(Hit::Tab(2)));
    assert_eq!(desk.tabs(), ["C", "D", "B"]);
    desk.press(Target::Strip(Hit::Tab(0)));
    desk.machine.end("C", 1);
    desk.rest();
    desk.shell.drop_tab(Target::Strip(Hit::Tab(1)));
    assert_eq!(desk.tabs(), ["D", "B"]);
}

#[test]
fn on_the_home_screen_a_digit_opens_that_program() {
    let mut desk = Desk::new(&[("A", Good), ("B", Good)]);
    desk.key(b'2'.into());
    assert_eq!(desk.tabs(), ["B"]);
}

#[test]
fn closing_activates_a_neighbour_and_the_last_one_leaves_home() {
    let mut desk = Desk::new(&[("A", Good), ("B", Good), ("C", Good)]);
    for name in ["A", "B", "C"] {
        desk.open(name);
    }
    desk.machine.take_log();
    desk.press(Target::Strip(Hit::Tab(1)));
    desk.press(Target::Strip(Hit::Close(1)));
    assert_eq!(
        (desk.tabs().len(), desk.active().as_deref()),
        (2, Some("C"))
    );
    // One in the background: the screen stays.
    desk.press(Target::Strip(Hit::Close(0)));
    assert_eq!(desk.active().as_deref(), Some("C"));
    desk.press(Target::Strip(Hit::Close(0)));
    assert!(desk.shell.tabs().is_empty());
    assert_eq!(desk.shell.notice(), None);
    assert_eq!(
        desk.machine.take_log(),
        [
            "desktop: closed B",
            "desktop: closed A",
            "desktop: closed C"
        ]
    );
    desk.open("B");
    assert_eq!(desk.tabs(), ["B"]);
}

#[test]
fn the_menu_lists_the_programs_and_takes_the_keys() {
    let mut desk = Desk::new(&[("A", Good), ("B", Good)]);
    desk.open("B");
    desk.press(Target::Strip(Hit::Plus));
    assert_eq!(desk.shell.menu(), Some(1), "on the active program");
    desk.key(sys::KEY_UP);
    desk.key(b'x'.into());
    assert_eq!(desk.shell.menu(), Some(0));
    desk.key(sys::KEY_ENTER);
    assert_eq!(
        (desk.shell.menu(), desk.tabs()),
        (None, vec!["B".into(), "A".into()])
    );

    // The plus, Esc and a click elsewhere close it and change nothing else.
    for close in [
        Some(Target::Strip(Hit::Plus)),
        Some(Target::Elsewhere),
        None,
    ] {
        desk.press(Target::Strip(Hit::Plus));
        assert!(desk.shell.menu().is_some() && desk.machine.menu_window);
        match close {
            Some(target) => desk.press(target),
            None => desk.key(sys::KEY_ESC),
        }
        assert!(desk.shell.menu().is_none() && !desk.machine.menu_window);
        assert_eq!(desk.active().as_deref(), Some("A"));
    }
    desk.press(Target::Strip(Hit::Plus));
    desk.press(Target::MenuRow(1));
    assert_eq!(desk.active().as_deref(), Some("B"));
    desk.press(Target::Strip(Hit::Plus));
    desk.press(Target::Strip(Hit::Close(0)));
    assert_eq!((desk.shell.menu(), desk.tabs()), (None, vec!["A".into()]));
    assert!(desk.machine.program("B").keys.is_empty());
}

#[test]
fn the_programs_are_read_each_time_the_menu_opens() {
    let mut desk = Desk::new(&[]);
    assert!(desk.shell.programs().is_empty());
    desk.press(Target::Strip(Hit::Plus));
    desk.key(sys::KEY_ENTER);
    assert_eq!(desk.shell.menu(), Some(0), "an empty menu opens nothing");
    desk.key(sys::KEY_ESC);
    desk.machine.list = b"A\n".to_vec();
    desk.machine.behaviours.push(("A", Good));
    desk.press(Target::Strip(Hit::Plus));
    desk.key(b'1'.into());
    assert_eq!(desk.tabs(), ["A"]);
    assert_eq!(desk.machine.lists, 2);
    assert!(desk.shell.programs().is_empty(), "kept only with the menu");
}

#[test]
fn a_menu_that_cannot_be_shown_is_a_notice() {
    let mut desk = Desk::new(&[("A", Good)]);
    desk.press(Target::Strip(Hit::Plus));
    desk.shell.menu_failed(&mut desk.machine, sys::ENOMEM);
    assert_eq!(desk.shell.menu(), None);
    assert_eq!(desk.shell.notice(), Some(Notice::NoMenu(sys::ENOMEM)));
}

#[test]
fn a_refused_program_leaves_the_screen_as_it_was() {
    let mut desk = Desk::new(&[
        ("A", Good),
        ("B", Good),
        ("F", Fails(-12)),
        ("U", EndsAtStart(sys::EIO)),
    ]);
    desk.open("A");
    for errno in [
        sys::EAGAIN,
        sys::E2BIG,
        sys::ENOEXEC,
        sys::ENOENT,
        sys::ENOMEM,
        sys::EIO,
    ] {
        desk.machine.take_log();
        desk.machine.spawn_errno = Some(errno);
        desk.open("B");
        assert_eq!(
            desk.shell.notice(),
            Some(Notice::Refused(named("B"), errno))
        );
        assert_eq!(
            desk.machine.take_log(),
            [format!("desktop: cannot open B errno={errno}")]
        );
    }
    assert_eq!(desk.tabs(), ["A"]);

    // The process starts and cannot read its program.
    desk.machine.spawn_errno = None;
    desk.machine.take_log();
    desk.open("U");
    assert_eq!(
        desk.shell.notice(),
        Some(Notice::Refused(named("U"), sys::EIO))
    );
    assert_eq!(
        desk.machine.take_log(),
        [format!("desktop: cannot open U errno={}", sys::EIO)]
    );
    assert_eq!(desk.tabs(), ["A"]);

    // The program starts and cannot get its window.
    desk.open("F");
    assert_eq!(desk.shell.notice(), Some(Notice::Refused(named("F"), -12)));
    assert_eq!(
        desk.machine.take_log(),
        ["desktop: cannot open F errno=-12"]
    );
    assert_eq!(desk.tabs(), ["A"]);
    desk.still_works();
}

#[test]
fn a_full_strip_opens_nothing() {
    let names = names(0..=MAX_TABS);
    let mut desk = Desk::new(&good(&names));
    for name in &names {
        desk.open(name);
    }
    assert_eq!(desk.tabs().len(), MAX_TABS);
    assert_eq!(desk.machine.programs.len(), MAX_TABS);
    let last = named(names[MAX_TABS]);
    assert_eq!(
        desk.shell.notice(),
        Some(Notice::Refused(last, sys::EAGAIN))
    );
    // Every one of them answers, and all end.
    for _ in 0..MAX_TABS {
        desk.key(sys::KEY_TAB);
    }
    assert!(desk.machine.programs.iter().all(|p| p.shows == 2));
    while !desk.shell.tabs().is_empty() {
        desk.press(Target::Strip(Hit::Close(0)));
    }
    assert!(desk.machine.programs.iter().all(|p| p.reaped));
}

/// More programs than rows: the last row shows the others, and the menu opens
/// where the active program is.
#[test]
fn a_long_menu_has_pages() {
    let mut desk = Desk::new(&good(&names(10..50)));
    desk.press(Target::Strip(Hit::Plus));
    assert_eq!((desk.shell.menu_rows(), desk.shell.menu()), (16, Some(0)));
    desk.press(Target::MenuRow(15));
    assert_eq!(desk.shell.menu_view(), Some((MenuKind::Programs, 1, 0)));
    assert!(desk.machine.menu_window && desk.tabs().is_empty());
    desk.press(Target::MenuRow(4));
    assert_eq!(desk.tabs(), ["P29"]);
    desk.press(Target::Strip(Hit::Plus));
    assert_eq!(desk.shell.menu_view(), Some((MenuKind::Programs, 1, 4)));
    // With the keys, to the last page and round to the first.
    for page in [2, 0] {
        desk.key(sys::KEY_END);
        desk.key(sys::KEY_ENTER);
        assert_eq!(desk.shell.menu_view(), Some((MenuKind::Programs, page, 0)));
    }
    desk.key(b'2'.into());
    assert_eq!(desk.tabs(), ["P29", "P11"]);
    desk.press(Target::Strip(Hit::Page(0)));
    assert_eq!(desk.active().as_deref(), Some("P29"));
}

#[test]
fn a_program_that_ends_before_its_window_gets_no_tab() {
    for (code, line) in [(1, "desktop: B crashed"), (0, "desktop: closed B")] {
        for first in [false, true] {
            let mut desk = Desk::new(&[("A", Good), ("B", EndsAtStart(code))]);
            if first {
                desk.open("A");
            }
            desk.machine.take_log();
            desk.open("B");
            assert_eq!(desk.machine.take_log(), [line]);
            assert_eq!(desk.tabs().len(), usize::from(first));
            desk.still_works();
        }
    }
}

#[test]
fn a_crash_closes_only_that_tab() {
    let mut desk = Desk::new(&[("A", Good), ("B", Good), ("C", Good)]);
    for name in ["A", "B", "C"] {
        desk.open(name);
    }
    desk.press(Target::Strip(Hit::Tab(1)));
    desk.machine.take_log();
    // On the screen, with the menu open.
    desk.press(Target::Strip(Hit::Plus));
    desk.machine.end("B", 1);
    desk.poll();
    assert_eq!(desk.machine.take_log(), ["desktop: B crashed"]);
    assert_eq!(desk.shell.notice(), Some(Notice::Crashed(named("B"))));
    assert_eq!(
        (desk.tabs().len(), desk.active().as_deref()),
        (2, Some("C"))
    );
    // In the background, without an error.
    desk.machine.end("A", 0);
    desk.poll();
    assert_eq!(desk.machine.take_log(), ["desktop: closed A"]);
    assert_eq!(desk.shell.notice(), Some(Notice::Ended(named("A"))));
    assert_eq!(desk.active().as_deref(), Some("C"));
    desk.machine.end("C", -1);
    desk.poll();
    assert_eq!(desk.machine.take_log(), ["desktop: C crashed"]);
    assert!(desk.shell.tabs().is_empty());
    desk.still_works();
}

/// The plus moves with the tabs and the menu's window does not, so the menu
/// closes whoever ends, and a click cannot reach another row than the one seen.
#[test]
fn the_menu_closes_when_a_tab_is_lost() {
    for (ended, left) in [("A", Some("B")), ("B", Some("A"))] {
        let mut desk = Desk::new(&[("A", Good), ("B", Good)]);
        desk.open("A");
        desk.open("B");
        desk.press(Target::Strip(Hit::Plus));
        assert!(desk.machine.menu_window);
        desk.machine.end(ended, 1);
        desk.poll();
        assert_eq!((desk.shell.menu(), desk.machine.menu_window), (None, false));
        assert_eq!(desk.active().as_deref(), left);
        assert_eq!(desk.shell.notice(), Some(Notice::Crashed(named(ended))));
    }
}

#[test]
fn a_list_that_cannot_be_read_is_a_notice_on_the_screen() {
    let mut desk = Desk::new(&[("A", Good)]);
    desk.machine.list_errno = Some(sys::EIO);
    desk.shell.take_changed();
    desk.type_key(b'1'.into());
    assert_eq!(desk.shell.notice(), Some(Notice::NoMenu(sys::EIO)));
    assert!(desk.shell.take_changed(), "painted");
    desk.press(Target::Strip(Hit::Plus));
    assert_eq!(desk.shell.notice(), Some(Notice::NoMenu(sys::EIO)));
    assert!(desk.shell.tabs().is_empty());
}

#[test]
fn every_program_can_end_at_once() {
    let mut desk = Desk::new(&[("A", Good), ("B", Good), ("C", Good)]);
    for name in ["A", "B", "C"] {
        desk.open(name);
    }
    for name in ["A", "B", "C"] {
        desk.machine.end(name, 1);
    }
    desk.poll();
    assert!(desk.shell.tabs().is_empty());
}

/// The tab dies between the key and the switch: the switch finds out.
#[test]
fn a_switch_to_or_from_a_dead_program_goes_on() {
    for dead in ["A", "B"] {
        let mut desk = Desk::new(&[("A", Good), ("B", Good), ("C", Good)]);
        for name in ["A", "C", "B"] {
            desk.open(name);
        }
        desk.machine.end(dead, 1);
        desk.key(sys::KEY_TAB);
        assert!(!desk.tabs().contains(&dead.to_string()));
        assert_eq!(desk.shell.notice(), Some(Notice::Crashed(named(dead))));
        desk.still_works();
    }
}

#[test]
fn a_program_that_never_shows_is_ended_in_time() {
    let mut desk = Desk::new(&[("A", Good), ("B", Deaf)]);
    desk.open("A");
    desk.machine.take_log();
    let started = desk.machine.clock;
    desk.open("B");
    let took = desk.machine.clock - started;
    assert!((OPEN_MS..OPEN_MS + 200).contains(&took), "{took}");
    assert_eq!(desk.machine.take_log(), ["desktop: B did not answer"]);
    assert_eq!(desk.shell.notice(), Some(Notice::Silent(named("B"))));
    assert_eq!(desk.tabs(), ["A"]);
    desk.still_works();
}

#[test]
fn a_program_that_does_not_hide_or_show_again_loses_its_tab() {
    for (behaviour, line) in [
        (KeepsWindow, "desktop: B did not answer"),
        (ShowsOnce, "desktop: B did not answer"),
        (EndsOnHide(1), "desktop: B crashed"),
        (EndsOnHide(0), "desktop: closed B"),
    ] {
        let mut desk = Desk::new(&[("A", Good), ("B", behaviour)]);
        desk.open("A");
        desk.open("B");
        desk.machine.take_log();
        let started = desk.machine.clock;
        desk.key(sys::KEY_TAB);
        desk.key(sys::KEY_TAB);
        assert_eq!(desk.machine.take_log(), [line], "{behaviour:?}");
        assert_eq!(desk.tabs(), ["A"]);
        assert!(desk.machine.clock - started < ANSWER_MS + 300);
        desk.still_works();
    }
}

/// The close button closes it whatever the program does, once.
#[test]
fn a_tab_closes_even_if_its_program_does_not_help() {
    for behaviour in [Good, KeepsWindow, EndsOnHide(1), EndsOnHide(0)] {
        let mut desk = Desk::new(&[("A", Good), ("B", behaviour)]);
        desk.open("A");
        desk.open("B");
        desk.machine.take_log();
        desk.press(Target::Strip(Hit::Close(1)));
        assert_eq!(desk.machine.take_log().len(), 1, "{behaviour:?}");
        assert_eq!(desk.tabs(), ["A"]);
        desk.still_works();
    }
}

/// Opening a connection keeps every process waiting in the kernel while the
/// clock goes on. The program is not at fault.
#[test]
fn a_jump_of_the_clock_is_not_a_missing_answer() {
    let mut desk = Desk::new(&[("A", Good), ("B", Good)]);
    desk.machine.step_ms = 60_000;
    desk.open("A");
    desk.open("B");
    desk.machine.program("B").behaviour = Deaf;
    desk.type_key(sys::KEY_TAB);
    desk.turns(20);
    desk.machine.program("B").behaviour = Good;
    desk.rest();
    assert_eq!((desk.tabs().len(), desk.shell.notice()), (2, None));
}

#[test]
fn a_wait_ends_without_a_clock_too() {
    let mut desk = Desk::new(&[("B", Deaf)]);
    desk.machine.clock = -1;
    desk.open("B");
    assert_eq!(desk.shell.notice(), Some(Notice::Silent(named("B"))));
}

/// Answers of another process, of this one to an older question, and garbage.
#[test]
fn a_message_nobody_waits_for_changes_nothing() {
    let mut desk = Desk::new(&[("A", Good), ("B", Deaf), ("C", Good)]);
    desk.open("A");
    let first = desk.machine.program("A").pid;
    let forged = |desk: &mut Desk, pid: u32| {
        for message in [
            ToShell::Shown { pid },
            ToShell::Hidden { pid },
            ToShell::Failed { pid, errno: -1 },
        ] {
            desk.machine.inbox.extend(message.encode().as_bytes());
        }
        desk.machine.inbox.extend([0xFF, b's', 1]);
    };
    forged(&mut desk, first);
    desk.poll();
    assert_eq!((desk.tabs(), desk.shell.notice()), (vec!["A".into()], None));

    // B never answers; the others' messages are not its answer.
    forged(&mut desk, first + 7);
    desk.open("B");
    assert_eq!(desk.shell.notice(), Some(Notice::Silent(named("B"))));
    // A late answer of the ended B is not C's.
    let ended = desk.machine.program("B").pid;
    forged(&mut desk, ended);
    desk.open("C");
    assert_eq!(
        (desk.tabs(), desk.shell.notice()),
        (vec!["A".into(), "C".into()], None)
    );
}

/// A program that does not read fills its inbox: keys are dropped and said so,
/// and it loses its tab at the next switch.
#[test]
fn a_full_inbox_drops_keys_and_does_not_stop_the_shell() {
    let mut desk = Desk::new(&[("A", Good), ("B", Good)]);
    desk.open("A");
    desk.open("B");
    desk.machine.take_log();
    desk.machine.program("B").behaviour = Deaf;
    for _ in 0..=sys::IPC_CAP / 5 {
        desk.type_key(b'x'.into());
    }
    let log = desk.machine.take_log();
    assert_eq!(log, ["desktop: key for B dropped errno=-13"]);
    desk.key(sys::KEY_TAB);
    assert_eq!(desk.tabs(), ["A"]);
    desk.still_works();
}

fn pid(desk: &mut Desk, name: &str) -> u32 {
    desk.machine.program(name).pid
}

/// The tab, its state and the way out are there before the program starts.
#[test]
fn an_opening_program_has_its_tab_at_once() {
    let mut desk = Desk::new(&[("A", Good), ("B", Deaf)]);
    desk.open("A");
    desk.ask("B");
    let opening = Some(Status::Opening(named("B")));
    assert_eq!(
        (desk.tabs().len(), desk.active().as_deref()),
        (2, Some("B"))
    );
    assert_eq!(desk.shell.status(), opening);
    assert_eq!(desk.machine.programs.len(), 1, "not started before a paint");
    desk.turns(5);
    assert_eq!(desk.machine.programs.len(), 2);
    assert!(desk.machine.on_screen().is_empty());
    assert_eq!(desk.shell.status(), opening);
    // Half of the time later it says so.
    desk.turns(300);
    assert_eq!(desk.shell.status(), Some(Status::Slow(named("B"))));
    assert_eq!(desk.machine.painted, desk.shell.status());
    desk.rest();
    assert_eq!(desk.shell.notice(), Some(Notice::Silent(named("B"))));
    assert_eq!(desk.active().as_deref(), Some("A"));
}

/// It goes back to the tab it was opened from, not to the neighbour.
#[test]
fn a_program_that_does_not_open_gives_way_to_the_tab_before() {
    for behaviour in [Fails(-12), EndsAtStart(1), EndsAtStart(0), Deaf] {
        let mut desk = Desk::new(&[("A", Good), ("B", Good), ("X", behaviour)]);
        desk.open("A");
        desk.open("B");
        desk.press(Target::Strip(Hit::Tab(0)));
        desk.open("X");
        assert_eq!(
            (desk.tabs().len(), desk.active().as_deref()),
            (2, Some("A"))
        );
        desk.still_works();
    }
}

/// Esc or the x, before the process exists, while it starts, and while the
/// program before still has to hide.
#[test]
fn an_opening_program_can_be_cancelled_at_any_moment() {
    for behaviour in [Good, Deaf, Fails(-12), EndsAtStart(1)] {
        for turns in 0..8 {
            for by_key in [false, true] {
                let mut desk = Desk::new(&[("A", Good), ("B", behaviour)]);
                desk.open("A");
                desk.ask("B");
                desk.turns(turns);
                let opening = desk.shell.tabs().get(1).is_some_and(|tab| !tab.opened);
                if !opening {
                    continue;
                }
                desk.machine.take_log();
                if by_key {
                    desk.type_key(sys::KEY_ESC);
                } else {
                    desk.click(Target::Strip(Hit::Close(1)));
                }
                assert_eq!(desk.tabs(), ["A"], "at once");
                desk.rest();
                assert_eq!(desk.machine.take_log(), ["desktop: closed B"]);
                assert_eq!(desk.shell.notice(), None);
                desk.still_works();
            }
        }
    }
}

/// Going away while it opens: it opens behind, and is there later.
#[test]
fn a_program_left_while_it_opens_stays_behind() {
    for turns in 0..8 {
        let mut desk = Desk::new(&[("A", Good), ("B", Good)]);
        desk.open("A");
        desk.ask("B");
        desk.turns(turns);
        desk.click(Target::Strip(Hit::Tab(0)));
        assert_eq!(desk.shell.status(), None);
        desk.rest();
        assert_eq!(
            (desk.tabs().len(), desk.active().as_deref()),
            (2, Some("A"))
        );
        desk.key(sys::KEY_TAB);
        assert_eq!(desk.active().as_deref(), Some("B"));
        assert_eq!(
            desk.machine.take_log(),
            ["desktop: opened A", "desktop: opened B"]
        );
        assert_eq!(desk.machine.programs.len(), 2, "started once");
    }
}

/// The menu and another program while one opens.
#[test]
fn another_program_can_be_opened_meanwhile() {
    for turns in 0..8 {
        let mut desk = Desk::new(&[("A", Good), ("B", Good), ("C", Good)]);
        desk.open("A");
        desk.ask("B");
        desk.turns(turns);
        desk.click(Target::Strip(Hit::Plus));
        desk.turns(1);
        desk.type_key(b'3'.into());
        desk.rest();
        assert_eq!(desk.tabs(), ["A", "B", "C"]);
        assert_eq!(desk.active().as_deref(), Some("C"));
        assert_eq!(desk.shell.notice(), None);
    }
}

/// The program's window comes above the menu, so the menu is shown again.
#[test]
fn a_window_that_appears_does_not_leave_the_menu_covered() {
    for turns in 0..8 {
        let mut desk = Desk::new(&[("A", Good), ("B", Good)]);
        desk.open("A");
        desk.ask("B");
        desk.turns(turns);
        desk.click(Target::Strip(Hit::Plus));
        desk.rest();
        assert!(desk.shell.menu().is_some() && desk.machine.menu_window);
        assert_eq!(desk.active().as_deref(), Some("B"));
    }
}

/// Keys go to the tab that was active when they were typed, or nowhere.
#[test]
fn keys_of_a_transition_never_reach_another_program() {
    let mut desk = Desk::new(&[("A", Good), ("B", Good), ("C", Good)]);
    desk.open("A");
    desk.type_key(b'1'.into());
    desk.ask("B");
    while desk.shell.tabs().active().is_some_and(|tab| !tab.opened) {
        desk.type_key(b'x'.into());
        desk.turn();
    }
    desk.rest();
    assert!(desk.machine.program("B").keys.is_empty());
    desk.type_key(b'2'.into());
    // At every moment of the switch they are A's, in order.
    desk.type_key(sys::KEY_TAB);
    for key in b"abcdef" {
        desk.type_key(i64::from(*key));
        desk.turn();
    }
    desk.rest();
    // Two switches at once.
    desk.type_key(sys::KEY_TAB);
    desk.type_key(b'3'.into());
    desk.type_key(sys::KEY_TAB);
    desk.type_key(b'g'.into());
    desk.rest();
    let text = |desk: &mut Desk, name: &str| -> String {
        let keys = desk.machine.program(name).keys.iter();
        keys.map(|key| *key as u8 as char).collect()
    };
    assert_eq!(text(&mut desk, "A"), "1abcdefg");
    assert_eq!(text(&mut desk, "B"), "23");
}

#[test]
fn quick_switches_end_at_the_last_one() {
    let names = ["A", "B", "C"];
    for turns in 0..5 {
        for switches in 1..=7 {
            let mut desk = Desk::new(&names.map(|name| (name, Good)));
            for name in names {
                desk.open(name);
            }
            desk.machine.take_log();
            for _ in 0..switches {
                desk.type_key(sys::KEY_TAB);
                desk.turns(turns);
            }
            desk.rest();
            assert_eq!(desk.active().as_deref(), Some(names[(2 + switches) % 3]));
            assert_eq!(
                (desk.shell.notice(), desk.machine.take_log().len()),
                (None, 0)
            );
        }
    }
}

/// The strip and the menu answer while a program does not hide, and closing it
/// does not wait for its time to be over.
#[test]
fn a_stuck_program_stops_nothing() {
    let mut desk = Desk::new(&[("A", Good), ("B", Good), ("C", Good)]);
    for name in ["A", "B", "C"] {
        desk.open(name);
    }
    desk.machine.program("C").behaviour = Deaf;
    desk.type_key(sys::KEY_TAB);
    desk.turns(10);
    assert_eq!(desk.active().as_deref(), Some("A"));
    assert_eq!(desk.machine.on_screen(), ["C"]);
    desk.click(Target::Strip(Hit::Plus));
    desk.turns(1);
    assert!(desk.machine.menu_window);
    desk.type_key(sys::KEY_ESC);
    desk.click(Target::Strip(Hit::Tab(1)));
    desk.turns(100);
    assert_eq!(desk.shell.status(), Some(Status::Slow(named("C"))));
    assert_eq!(desk.active().as_deref(), Some("B"));
    desk.machine.take_log();
    desk.click(Target::Strip(Hit::Close(2)));
    assert_eq!(desk.tabs(), ["A", "B"]);
    assert!(desk.machine.on_screen().is_empty(), "at once");
    desk.turns(3);
    desk.check();
    assert_eq!(desk.machine.take_log(), ["desktop: closed C"]);
    desk.still_works();
}

/// Slow, but in time: it keeps its tab, and nobody gets a wrong answer.
#[test]
fn a_program_that_answers_late_but_in_time_goes_on() {
    let mut desk = Desk::new(&[("A", Good), ("B", Good)]);
    desk.open("A");
    desk.open("B");
    desk.machine.program("B").behaviour = Deaf;
    desk.type_key(sys::KEY_TAB);
    desk.turns(150);
    assert_eq!(desk.shell.status(), Some(Status::Slow(named("B"))));
    // Back to it while it is stuck; it then hides, and shows again.
    desk.type_key(sys::KEY_TAB);
    desk.machine.program("B").behaviour = Good;
    desk.rest();
    assert_eq!(
        (desk.tabs().len(), desk.active().as_deref()),
        (2, Some("B"))
    );
    assert_eq!(desk.shell.notice(), None);
    desk.still_works();
}

/// The question waits for room in a full inbox and is not lost.
#[test]
fn a_question_reaches_an_inbox_that_was_full() {
    let mut desk = Desk::new(&[("A", Good), ("B", Good)]);
    desk.open("A");
    desk.open("B");
    desk.machine.program("B").behaviour = Deaf;
    for _ in 0..=sys::IPC_CAP / 5 {
        desk.type_key(b'x'.into());
    }
    // To the last byte: the shortest question has no room.
    desk.machine.program("B").inbox.resize(sys::IPC_CAP, 0);
    desk.type_key(sys::KEY_TAB);
    desk.turns(20);
    desk.machine.program("B").behaviour = Good;
    desk.rest();
    assert_eq!(
        (desk.tabs().len(), desk.active().as_deref()),
        (2, Some("A"))
    );
}

/// A crash at each moment of a switch, of the one that leaves and of the one
/// that comes.
#[test]
fn a_crash_in_the_middle_of_a_switch() {
    for turns in 0..5 {
        for dead in ["A", "B"] {
            let mut desk = Desk::new(&[("A", Good), ("B", Good)]);
            desk.open("A");
            desk.open("B");
            desk.machine.take_log();
            desk.type_key(sys::KEY_TAB);
            desk.turns(turns);
            desk.machine.end(dead, 1);
            desk.rest();
            assert_eq!(
                desk.machine.take_log(),
                [format!("desktop: {dead} crashed")]
            );
            assert_eq!(desk.tabs().len(), 1);
            desk.still_works();
        }
    }
}

/// The tab goes at once; the next window waits until the old one is gone.
#[test]
fn a_process_that_ends_slowly_does_not_stop_the_close() {
    let mut desk = Desk::new(&[("A", Good), ("B", Good)]);
    desk.open("A");
    desk.open("B");
    desk.machine.take_log();
    desk.machine.dying_turns = 20;
    desk.click(Target::Strip(Hit::Close(1)));
    assert_eq!(desk.tabs(), ["A"]);
    desk.turns(10);
    assert_eq!(desk.machine.on_screen(), ["B"]);
    assert!(desk.machine.take_log().is_empty(), "only when it has ended");
    // The same program again, while its old process ends.
    desk.ask("B");
    desk.rest();
    assert_eq!(desk.tabs(), ["A", "B"]);
    assert_eq!(
        desk.machine.take_log(),
        ["desktop: closed B", "desktop: opened B"]
    );
}

#[test]
fn a_process_that_never_ends_is_said_once_and_left_behind() {
    let mut desk = Desk::new(&[("B", Good)]);
    desk.open("B");
    desk.machine.take_log();
    desk.machine.dying_turns = u32::MAX;
    desk.click(Target::Strip(Hit::Close(0)));
    desk.turns(1_000);
    assert_eq!(desk.machine.take_log(), ["desktop: B did not end"]);
    assert!(desk.shell.screen.is_none() && desk.tabs().is_empty());
}

/// Processes that are ending count for the limit, so there is always room to
/// remember one more.
#[test]
fn closing_and_opening_quickly_loses_no_process() {
    let names = names(0..MAX_TABS);
    let mut desk = Desk::new(&good(&names));
    desk.machine.dying_turns = 30;
    for name in &names {
        desk.open(name);
    }
    for _ in 0..names.len() {
        desk.click(Target::Strip(Hit::Close(0)));
    }
    desk.ask("P0");
    assert_eq!(
        desk.shell.notice(),
        Some(Notice::Refused(named("P0"), sys::EAGAIN))
    );
    desk.rest();
    desk.open("P0");
    assert_eq!(desk.tabs(), ["P0"]);
}

/// Late, repeated and invented answers during a switch.
#[test]
fn a_wrong_answer_does_not_move_a_switch_on() {
    let mut desk = Desk::new(&[("A", Good), ("B", Good), ("C", Good)]);
    for name in ["A", "C", "B"] {
        desk.open(name);
    }
    desk.machine.take_log();
    let (a, b, c) = (
        pid(&mut desk, "A"),
        pid(&mut desk, "B"),
        pid(&mut desk, "C"),
    );
    desk.machine.program("B").behaviour = Deaf;
    desk.type_key(sys::KEY_TAB);
    let not_answers = [
        ToShell::Shown { pid: b },
        ToShell::Failed { pid: b, errno: -1 },
        ToShell::Shown { pid: a },
        ToShell::Hidden { pid: a },
        ToShell::Failed { pid: a, errno: -1 },
        ToShell::Hidden { pid: c },
        ToShell::Hidden { pid: 0 },
    ];
    for message in not_answers {
        desk.machine.inbox.extend(message.encode().as_bytes());
        desk.turns(2);
        assert_eq!(desk.machine.on_screen(), ["B"], "{message:?}");
        assert_eq!(desk.machine.program("A").shows, 1, "{message:?}");
    }
    assert_eq!((desk.tabs().len(), desk.shell.notice()), (3, None));
    assert!(desk.machine.log.is_empty());
}

/// A program that never stops sending has a bounded part of each turn.
#[test]
fn a_flood_of_messages_does_not_hold_the_shell() {
    struct Flood(Machine);
    impl System for Flood {
        fn receive(&mut self, out: &mut [u8]) -> i64 {
            out.fill(b'z');
            out.len() as i64
        }
        fn app_list(&mut self, out: &mut [u8]) -> i64 {
            self.0.app_list(out)
        }
        fn spawn_path(&mut self, path: &[u8], argv: &[u8]) -> i64 {
            self.0.spawn_path(path, argv)
        }
        fn fs_grant(&mut self, pid: u32, root: &[u8]) -> i64 {
            self.0.fs_grant(pid, root)
        }
        fn has_folder(&mut self, path: &[u8]) -> bool {
            self.0.has_folder(path)
        }
        fn waitpid(&mut self, pid: u32) -> i64 {
            self.0.waitpid(pid)
        }
        fn kill(&mut self, pid: u32) -> i64 {
            self.0.kill(pid)
        }
        fn send(&mut self, pid: u32, message: &[u8]) -> i64 {
            self.0.send(pid, message)
        }
        fn driver_info(&mut self, out: &mut [u8]) -> i64 {
            self.0.driver_info(out)
        }
        fn power_off(&mut self) -> i64 {
            self.0.power_off()
        }
        fn sshd_state(&mut self, op: u64) -> i64 {
            self.0.sshd_state(op)
        }
        fn kernel_log_read(&mut self, seq: u64, out: &mut [u8]) -> i64 {
            self.0.kernel_log_read(seq, out)
        }
        fn steplog_read(&mut self, out: &mut [u8]) -> i64 {
            self.0.steplog_read(out)
        }
        fn driver_retry(&mut self) -> i64 {
            self.0.driver_retry()
        }
        fn load_language(&mut self, out: &mut [u8]) -> i64 {
            self.0.load_language(out)
        }
        fn save_language(&mut self, code: &[u8]) -> i64 {
            self.0.save_language(code)
        }
        fn time(&mut self) -> i64 {
            self.0.time()
        }
        fn print(&mut self, line: &str) {
            self.0.print(line);
        }
        fn close_menu(&mut self) {
            self.0.close_menu();
        }
    }
    let mut flood = Flood(Machine::new(&[]));
    Shell::new(CLIENT).poll(&mut flood);
}

/// Thousands of inputs at random moments, with programs that get stuck, come
/// back and crash. [`Desk::check_always`] looks after each one.
#[test]
fn any_order_of_inputs_and_failures_keeps_the_rules() {
    const NAMES: [&str; 5] = ["A", "B", "C", "D", "E"];
    for seed in 1..=60u32 {
        let mut desk = Desk::new(&[
            ("A", Good),
            ("B", Good),
            ("C", Fails(-12)),
            ("D", EndsAtStart(1)),
            ("E", EndsOnHide(1)),
        ]);
        let mut state = seed;
        let mut random = |below: usize| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 16) as usize % below
        };
        for _ in 0..400 {
            desk.machine.dying_turns = random(3) as u32;
            match random(12) {
                0 => desk.ask(NAMES[random(5)]),
                1 => desk.type_key(sys::KEY_TAB),
                2 => desk.click(Target::Strip(Hit::Tab(random(5)))),
                3 => desk.click(Target::Strip(Hit::Close(random(5)))),
                4 => desk.click(Target::Strip(Hit::Plus)),
                5 => desk.type_key(b'x'.into()),
                6 => {
                    let at = random(5);
                    let live = |p: &&mut Program| p.name == NAMES[at] && p.code.is_none();
                    if let Some(program) = desk.machine.programs.iter_mut().rfind(live) {
                        match random(3) {
                            0 => program.behaviour = Deaf,
                            1 => program.behaviour = Good,
                            _ => {
                                program.code = Some(1);
                                program.shown = false;
                            }
                        }
                    }
                }
                7 => {
                    desk.click(Target::Strip(Hit::System));
                    desk.click(Target::MenuRow(2));
                }
                8 => desk.type_key([sys::KEY_CTRL_L, sys::KEY_CTRL_R][random(2)]),
                9 => {
                    desk.shell.drop_tab(Target::Strip(Hit::Tab(random(5))));
                    desk.check_always();
                }
                _ => desk.turns(random(40) as u32),
            }
        }
        desk.machine.dying_turns = 0;
        for program in &mut desk.machine.programs {
            program.behaviour = Good;
        }
        desk.rest();
        let settings = |tab: &Tab| tab.content == Content::Settings;
        assert!(desk.shell.tabs().iter().filter(settings).count() <= 1);
        assert!(
            !desk
                .machine
                .log
                .iter()
                .any(|line| line.contains("did not end"))
        );
    }
}

/// Leaving a program does not shorten its time to open, nor make it longer.
#[test]
fn a_program_left_while_it_opens_keeps_its_time() {
    for (wakes, turns) in [(true, 3), (true, 200), (false, 3), (false, 200)] {
        let mut desk = Desk::new(&[("A", Good), ("B", Deaf)]);
        desk.open("A");
        desk.machine.take_log();
        desk.ask("B");
        let asked = desk.machine.clock;
        desk.turns(turns);
        desk.click(Target::Strip(Hit::Tab(0)));
        while desk.machine.clock < asked + OPEN_MS - 200 {
            desk.turn();
        }
        assert_eq!(desk.tabs(), ["A", "B"], "it still has time");
        if wakes {
            desk.machine.program("B").behaviour = Good;
        }
        desk.rest();
        assert_eq!(desk.active().as_deref(), Some("A"));
        if wakes {
            assert_eq!(desk.machine.take_log(), ["desktop: opened B"]);
            assert_eq!((desk.tabs().len(), desk.shell.notice()), (2, None));
        } else {
            assert_eq!(desk.machine.take_log(), ["desktop: B did not answer"]);
            assert!(desk.machine.clock < asked + OPEN_MS + 200);
        }
        desk.still_works();
    }
}

/// It opened at the last moment and was left before: hiding has its own time.
#[test]
fn a_program_that_opens_late_has_time_to_hide() {
    let mut desk = Desk::new(&[("A", Good), ("B", Deaf)]);
    desk.open("A");
    desk.ask("B");
    desk.turns(3);
    desk.click(Target::Strip(Hit::Tab(0)));
    desk.turns(400);
    let shown = ToShell::Shown {
        pid: pid(&mut desk, "B"),
    };
    desk.machine.inbox.extend(shown.encode().as_bytes());
    desk.turns(150);
    assert_eq!(desk.tabs(), ["A", "B"]);
    desk.machine.program("B").behaviour = Good;
    desk.rest();
    assert_eq!((desk.tabs().len(), desk.shell.notice()), (2, None));
}

/// Two open tabs, A in front; the other one reads nothing and its inbox is
/// full, so no question gets there.
fn unreachable_behind() -> Desk {
    let mut desk = Desk::new(&[("A", Good), ("B", Good)]);
    desk.open("B");
    desk.open("A");
    desk.machine.take_log();
    let behind = desk.machine.program("B");
    behind.behaviour = Deaf;
    behind.inbox.resize(sys::IPC_CAP, 0);
    desk
}

/// Nobody asked it to show anything, so there is nothing to wait for.
#[test]
fn a_program_that_was_never_asked_is_left_at_once() {
    let mut desk = unreachable_behind();
    desk.type_key(sys::KEY_TAB);
    desk.turns(5);
    assert!(desk.machine.on_screen().is_empty());
    desk.type_key(sys::KEY_TAB);
    desk.turns(3);
    assert_eq!(desk.machine.on_screen(), ["A"]);
    desk.turns(400);
    assert_eq!((desk.tabs().len(), desk.shell.notice()), (2, None));
}

#[test]
fn an_answer_before_the_question_does_not_count() {
    // To the one that comes.
    let mut desk = unreachable_behind();
    let behind = pid(&mut desk, "B");
    desk.type_key(sys::KEY_TAB);
    desk.turns(5);
    let shown = ToShell::Shown { pid: behind };
    desk.machine.inbox.extend(shown.encode().as_bytes());
    desk.turns(5);
    desk.machine.program("B").behaviour = Good;
    desk.rest();
    assert_eq!(desk.machine.on_screen(), ["B"]);

    // To the one that leaves: its window is still there.
    let front = desk.machine.program("B");
    front.behaviour = Deaf;
    front.inbox.resize(sys::IPC_CAP, 0);
    desk.type_key(sys::KEY_TAB);
    desk.turns(2);
    let hidden = ToShell::Hidden { pid: behind };
    desk.machine.inbox.extend(hidden.encode().as_bytes());
    desk.turns(10);
    assert_eq!(desk.machine.on_screen(), ["B"]);
    desk.machine.program("B").behaviour = Good;
    desk.rest();
    assert_eq!(
        (desk.tabs().len(), desk.active().as_deref()),
        (2, Some("A"))
    );
}

/// Its window came and went before the shell looked: nobody saw it open.
#[test]
fn a_program_that_shows_and_ends_at_once_never_opened() {
    let mut desk = Desk::new(&[("A", Good), ("B", Good), ("X", Good)]);
    desk.open("A");
    desk.open("B");
    desk.press(Target::Strip(Hit::Tab(0)));
    desk.machine.take_log();
    desk.ask("X");
    while !desk
        .machine
        .programs
        .iter()
        .any(|p| p.name == "X" && p.shown)
    {
        desk.turn();
    }
    desk.machine.end("X", 1);
    desk.rest();
    assert_eq!(desk.machine.take_log(), ["desktop: X crashed"]);
    assert_eq!(desk.active().as_deref(), Some("A"));
}

fn open_settings(desk: &mut Desk) {
    desk.click(Target::Strip(Hit::System));
    desk.click(Target::MenuRow(2));
    desk.turns(10);
}

#[test]
fn the_square_opens_and_closes_its_own_menu() {
    let mut desk = Desk::new(&[("A", Good)]);
    desk.press(Target::Strip(Hit::System));
    assert_eq!(desk.shell.menu_kind(), Some(MenuKind::System));
    assert_eq!((desk.shell.menu_rows(), desk.machine.lists), (3, 0));
    desk.press(Target::Strip(Hit::Plus));
    assert_eq!(desk.shell.menu_kind(), Some(MenuKind::Programs));
    desk.press(Target::Strip(Hit::System));
    assert_eq!(desk.shell.menu_kind(), Some(MenuKind::System));
    desk.press(Target::Strip(Hit::System));
    assert_eq!(desk.shell.menu_kind(), None);
}

#[test]
fn suspend_says_that_it_is_not_available() {
    let mut desk = Desk::new(&[("A", Good)]);
    desk.open("A");
    desk.press(Target::Strip(Hit::System));
    desk.press(Target::MenuRow(1));
    let notice = Notice::Unavailable(SystemItem::Suspend);
    assert_eq!(desk.shell.notice(), Some(notice));
    assert!(desk.shell.settings().is_none());
    assert_eq!(desk.active().as_deref(), Some("A"));
}

/// Only a yes turns the computer off, and nothing says yes by itself: not Enter
/// on the row that is selected at first, nor a second click where the first was.
#[test]
fn the_computer_is_turned_off_after_a_yes_alone() {
    let mut desk = Desk::new(&[("A", Good)]);
    desk.open("A");
    let ask = |desk: &mut Desk| {
        desk.press(Target::Strip(Hit::System));
        desk.press(Target::MenuRow(0));
        let view = Some((MenuKind::PowerOff, 0, 2));
        assert_eq!((desk.shell.menu_view(), desk.shell.menu_rows()), (view, 3));
    };
    ask(&mut desk);
    desk.press(Target::MenuRow(0));
    assert_eq!(desk.shell.menu_kind(), Some(MenuKind::PowerOff));
    desk.key(sys::KEY_ENTER);
    assert_eq!(desk.shell.menu_kind(), None);
    for no in [
        Target::MenuRow(2),
        Target::Elsewhere,
        Target::Strip(Hit::System),
    ] {
        ask(&mut desk);
        desk.press(no);
        assert_eq!(desk.shell.menu_kind(), None, "{no:?}");
    }
    ask(&mut desk);
    desk.key(sys::KEY_ESC);
    assert_eq!((desk.machine.power_offs, desk.shell.notice()), (0, None));

    ask(&mut desk);
    desk.press(Target::MenuRow(1));
    assert_eq!(desk.machine.power_offs, 1);
    let notice = Notice::CannotPowerOff(sys::EIO);
    assert_eq!(desk.shell.notice(), Some(notice), "it is still on");
    assert_eq!(desk.machine.on_screen(), ["A"]);
}

/// The settings are painted below every program's window, so there must be none.
#[test]
fn the_settings_are_a_tab_like_the_others() {
    let mut desk = Desk::new(&[("A", Good), ("B", Good)]);
    desk.open("A");
    open_settings(&mut desk);
    assert_eq!(desk.tabs(), ["A", SETTINGS]);
    assert_eq!(desk.active().as_deref(), Some(SETTINGS));
    assert!(desk.shell.settings().is_some());
    desk.rest();
    assert!(desk.machine.on_screen().is_empty());
    assert_eq!(desk.machine.programs.len(), 1, "it has no process");

    // Another program opens beside them, and they stay.
    desk.open("B");
    assert_eq!(desk.tabs(), ["A", SETTINGS, "B"]);
    assert!(desk.shell.settings().is_none());
    assert_eq!(desk.machine.on_screen(), ["B"]);

    // Its own click and the Tab key go there and away.
    desk.press(Target::Strip(Hit::Tab(1)));
    assert!(desk.shell.settings().is_some());
    desk.key(sys::KEY_TAB);
    assert_eq!(desk.machine.on_screen(), ["B"]);
    desk.key(sys::KEY_TAB);
    desk.key(sys::KEY_TAB);
    assert!(desk.shell.settings().is_some());

    // The keys are the settings' alone.
    desk.key(sys::KEY_DOWN);
    desk.key(b'k'.into());
    let section = desk.shell.settings().unwrap().section();
    assert_eq!(section, Section::Drivers);
    for name in ["A", "B"] {
        assert!(desk.machine.program(name).keys.is_empty(), "{name}");
    }
}

#[test]
fn opening_the_settings_again_goes_to_their_tab() {
    let mut desk = Desk::new(&[("A", Good)]);
    open_settings(&mut desk);
    let id = desk.shell.tabs().active().unwrap().id;
    desk.open("A");
    // From another tab, and from their own.
    for _ in 0..2 {
        open_settings(&mut desk);
        assert_eq!(desk.tabs(), [SETTINGS, "A"]);
        assert_eq!(desk.shell.tabs().active().unwrap().id, id);
        assert!(desk.machine.on_screen().is_empty());
    }
}

/// With Esc or with the x of the tab, from every place on the strip.
#[test]
fn closing_the_settings_takes_their_tab_away() {
    let ways: [fn(&mut Desk, usize); 2] = [
        |desk, _| desk.key(sys::KEY_ESC),
        |desk, at| desk.press(Target::Strip(Hit::Close(at))),
    ];
    for way in ways {
        for (at, next) in [(0, "A"), (1, "B"), (2, "B")] {
            let mut desk = Desk::new(&[("A", Good), ("B", Good)]);
            for tab in 0..3 {
                match tab {
                    _ if tab == at => open_settings(&mut desk),
                    _ if desk.machine.programs.is_empty() => desk.open("A"),
                    _ => desk.open("B"),
                }
            }
            desk.press(Target::Strip(Hit::Tab(at)));
            assert!(desk.shell.settings().is_some());
            desk.machine.take_log();
            way(&mut desk, at);
            assert_eq!(desk.tabs(), ["A", "B"]);
            assert!(desk.shell.settings().is_none());
            assert_eq!(desk.machine.on_screen(), [next], "a neighbour, as always");
            assert!(desk.machine.take_log().is_empty(), "no program closed");
        }
        let mut desk = Desk::new(&[]);
        open_settings(&mut desk);
        way(&mut desk, 0);
        assert!(desk.tabs().is_empty(), "the home screen");
    }

    // Closed while another tab is active, that one stays.
    let mut desk = Desk::new(&[("A", Good)]);
    open_settings(&mut desk);
    desk.open("A");
    desk.press(Target::Strip(Hit::Close(0)));
    assert_eq!(desk.tabs(), ["A"]);
    assert_eq!(desk.machine.on_screen(), ["A"]);
}

#[test]
fn a_full_strip_has_no_room_for_the_settings() {
    let names = names(0..MAX_TABS);
    let mut desk = Desk::new(&good(&names));
    for name in &names {
        desk.open(name);
    }
    open_settings(&mut desk);
    assert_eq!(desk.tabs().len(), MAX_TABS);
    assert!(desk.shell.settings().is_none());
    assert_eq!(desk.shell.notice(), Some(Notice::NoRoomForSettings));
    desk.press(Target::Strip(Hit::Close(0)));
    open_settings(&mut desk);
    assert!(desk.shell.settings().is_some());
    assert_eq!(desk.shell.notice(), None);
}

#[test]
fn the_ssh_switch_shows_what_the_kernel_says() {
    let switch = Target::Settings(settings::Hit::Switch);
    let mut desk = Desk::new(&[]);
    let ssh = |desk: &Desk| desk.shell.settings().unwrap().ssh();
    open_settings(&mut desk);
    assert_eq!(ssh(&desk), Ssh::Unavailable);
    desk.click(switch);
    assert!(desk.machine.ssh_asked.is_empty(), "there is no switch");

    // It started by itself, and is seen while the tab is active.
    desk.machine.ssh = sys::SSHD_RUNNING;
    desk.turns(60);
    assert_eq!(ssh(&desk), Ssh::Running);
    desk.click(switch);
    assert_eq!(ssh(&desk), Ssh::Stopped);
    desk.type_key(sys::KEY_ENTER);
    assert_eq!(ssh(&desk), Ssh::Running);
    let asked = [sys::SSHD_DISABLE, sys::SSHD_ENABLE];
    assert_eq!(desk.machine.ssh_asked, asked);
    assert_eq!(desk.shell.notice(), None);

    // Refused: the switch stays, and the person hears it.
    desk.machine.ssh_answer = sys::EAGAIN;
    desk.click(switch);
    assert_eq!(ssh(&desk), Ssh::Running);
    let notice = Notice::CannotSwitchSsh(sys::EAGAIN);
    assert_eq!(desk.shell.notice(), Some(notice));
}

#[test]
fn the_settings_open_where_they_were_closed() {
    let mut desk = Desk::new(&[]);
    open_settings(&mut desk);
    desk.type_key(sys::KEY_DOWN);
    desk.type_key(sys::KEY_ESC);
    open_settings(&mut desk);
    let settings = desk.shell.settings().unwrap();
    assert_eq!(settings.section(), Section::Drivers);
    assert_eq!(
        settings.devices().all()[0].state(Lang::English),
        "no driver"
    );
}

#[test]
fn the_log_is_read_only_while_it_is_in_sight_and_on() {
    let mut desk = Desk::new(&[]);
    desk.machine.log_records = 30;
    open_settings(&mut desk);
    let logs = Target::Settings(settings::Hit::Section(Section::Logs));
    desk.click(logs);
    desk.turns(200);
    assert_eq!(desk.machine.log_reads, 0);
    desk.click(Target::Settings(settings::Hit::Switch));
    desk.turns(10);
    assert_eq!(desk.shell.settings().unwrap().log().last(), 30);
    let reads = desk.machine.log_reads;
    desk.turns(30);
    assert_eq!(desk.machine.log_reads, reads, "not at every turn");
    desk.machine.log_records = 31;
    desk.turns(60);
    assert_eq!(desk.shell.settings().unwrap().log().last(), 31);
    desk.type_key(sys::KEY_ESC);
    let reads = desk.machine.log_reads;
    desk.turns(200);
    assert_eq!(desk.machine.log_reads, reads);
}

#[test]
fn what_the_system_does_is_read_twice_a_second() {
    let mut desk = Desk::new(&[("A", Good)]);
    desk.turn();
    assert!(desk.shell.steps().is_empty());
    desk.open("A");
    desk.machine.steps = "listo    uno\n";
    let before = desk.machine.step_reads;
    desk.turns(200);
    let reads = desk.machine.step_reads - before;
    assert!((3..=4).contains(&reads), "{reads} in 2 s");
    assert_eq!(desk.shell.steps().lines()[0].text(), "uno");
    assert_eq!(desk.machine.on_screen(), ["A"]);

    // Only news is painted.
    for _ in 0..200 {
        desk.shell.poll(&mut desk.machine);
        desk.machine.clock += 10;
        desk.shell.programs_ran();
        assert!(!desk.shell.take_changed());
    }
}

#[test]
fn trying_again_says_what_came_of_it() {
    let mut desk = Desk::new(&[("A", Good)]);
    desk.machine.steps = "error    uno\n";
    desk.open("A");
    assert!(desk.shell.steps().can_retry());
    desk.machine.retry = sys::EAGAIN;
    desk.press(Target::Retry);
    assert_eq!(desk.shell.notice(), Some(Notice::CannotRetry));

    desk.machine.retry = 0;
    desk.press(Target::Retry);
    assert_eq!(desk.shell.notice(), Some(Notice::Retrying));
    desk.machine.steps = "error    uno\nen curso dos\n";
    desk.turns(40);
    assert_eq!(desk.shell.notice(), Some(Notice::Retrying), "to be read");
    desk.turns(40);
    assert_eq!(desk.shell.notice(), None, "the panel says it");

    // A click that closes a menu does nothing else.
    desk.press(Target::Strip(Hit::System));
    desk.press(Target::Retry);
    assert_eq!(desk.machine.retries, 2);
    assert_eq!(desk.machine.on_screen(), ["A"]);
}

impl Desk {
    /// A sends its question, and the desktop reads it.
    fn asks(&mut self, name: &str, folder: Folder) {
        let pid = pid(self, name);
        let ask = ToShell::Ask { pid, folder };
        self.machine.inbox.extend(ask.encode().as_bytes());
        self.turn();
    }

    fn answers(&mut self, name: &str) -> Vec<(u8, i32)> {
        self.rest();
        core::mem::take(&mut self.machine.program(name).answers)
    }
}

const NO: i32 = sys::EPERM as i32;

#[test]
fn a_program_starts_with_its_own_files_and_no_other() {
    let mut desk = Desk::new(&[("A", Good), ("B", Good)]);
    desk.open("A");
    desk.open("B");
    assert_eq!(desk.machine.program("A").roots, ["/APP/A"]);
    assert_eq!(desk.machine.program("B").roots, ["/APP/B"]);
}

/// Without its files a program does not run, unless it has ended by itself.
#[test]
fn a_program_that_gets_no_files_is_ended() {
    let mut desk = Desk::new(&[("A", Good), ("B", Good)]);
    desk.open("A");
    desk.machine.grant_errno = Some(sys::ENOMEM);
    desk.ask("B");
    desk.rest();
    assert_eq!(desk.tabs(), ["A"]);
    assert!(desk.shell.notice().is_some());
    assert!(desk.machine.program("B").reaped);
    desk.machine.grant_errno = None;
    desk.still_works();
}

#[test]
fn the_person_allows_a_folder_until_the_program_ends() {
    let mut desk = Desk::new(&[("A", Good)]);
    desk.open("A");
    desk.asks("A", Folder::Documents);
    let question = desk.shell.question().unwrap();
    assert_eq!((question.selected, question.place), (Button::No, 1));
    desk.turns(50);
    assert!(desk.machine.on_screen().is_empty(), "nothing is above it");
    assert_eq!(desk.machine.program("A").roots, ["/APP/A"], "not yet");

    // What was being typed answers nothing, nor reaches the program.
    for key in *b"1y s" {
        desk.type_key(key.into());
    }
    desk.click(Target::Permission(Button::Always));
    assert_eq!(desk.shell.question(), Some(question));
    desk.type_key(sys::KEY_LEFT);
    desk.type_key(sys::KEY_ENTER);
    assert_eq!(desk.shell.question(), None);
    assert_eq!(desk.answers("A"), [(1, 0)]);
    assert_eq!(desk.machine.on_screen(), ["A"]);
    assert_eq!(desk.machine.program("A").roots, ["/APP/A", "/DOC"]);
    assert!(desk.machine.program("A").keys.is_empty());
}

#[test]
fn every_other_way_out_of_the_question_is_a_no() {
    let ways: [fn(&mut Desk); 6] = [
        |desk| desk.type_key(sys::KEY_ENTER),
        |desk| desk.type_key(sys::KEY_ESC),
        |desk| desk.click(Target::Permission(Button::No)),
        |desk| desk.click(Target::Strip(Hit::Tab(0))),
        |desk| desk.ask("B"),
        |desk| {
            desk.click(Target::Strip(Hit::System));
            desk.click(Target::MenuRow(2));
            desk.turn();
            desk.click(Target::Strip(Hit::Tab(1)));
        },
    ];
    for (at, way) in ways.into_iter().enumerate() {
        let mut desk = Desk::new(&[("B", Good), ("A", Good)]);
        desk.open("B");
        desk.open("A");
        desk.asks("A", Folder::Documents);
        assert!(desk.shell.question().is_some(), "{at}");
        // It takes an answer once A has hidden its window.
        desk.turns(3);
        way(&mut desk);
        assert_eq!(desk.answers("A"), [(1, NO)], "{at}");
        assert_eq!(desk.shell.question(), None, "{at}");
        assert_eq!(desk.machine.program("A").roots, ["/APP/A"], "{at}");
    }
}

#[test]
fn a_question_that_cannot_be_asked_is_answered_at_once() {
    let mut desk = Desk::new(&[("A", Good), ("B", Good)]);
    desk.open("A");
    desk.open("B");
    desk.asks("A", Folder::Documents);
    assert_eq!(desk.shell.question(), None, "nobody looks at A");
    assert_eq!(desk.answers("A"), [(0, sys::EAGAIN as i32)]);
    desk.asks("B", Folder::Downloads);
    assert_eq!(desk.answers("B"), [(0, sys::ENOENT as i32)]);
    desk.asks("B", Folder::Documents);
    desk.asks("B", Folder::Documents);
    desk.turns(3);
    desk.type_key(sys::KEY_ESC);
    let once = [(0, sys::EAGAIN as i32), (1, NO)];
    assert_eq!(desk.answers("B"), once);
}

/// Its answer must not reach the next program.
#[test]
fn the_question_goes_away_with_its_program() {
    let mut desk = Desk::new(&[("A", Good), ("B", Good)]);
    desk.open("B");
    desk.open("A");
    desk.asks("A", Folder::Documents);
    desk.machine.end("A", 1);
    desk.rest();
    assert_eq!(desk.shell.question(), None);
    assert_eq!(desk.tabs(), ["B"]);
    assert_eq!(desk.machine.program("B").roots, ["/APP/B"]);
    desk.still_works();
}

/// A program that stays above the question cannot have it answered.
#[test]
fn a_covered_question_takes_no_answer() {
    let mut desk = Desk::new(&[("A", KeepsWindow)]);
    desk.open("A");
    desk.asks("A", Folder::Documents);
    assert_eq!(desk.machine.on_screen(), ["A"]);
    desk.type_key(sys::KEY_LEFT);
    desk.type_key(sys::KEY_ENTER);
    desk.click(Target::Permission(Button::Once));
    assert_eq!(desk.shell.question().unwrap().selected, Button::No);
    assert_eq!(desk.machine.program("A").roots, ["/APP/A"]);
    desk.rest();
    assert!(desk.tabs().is_empty(), "it did not hide in time");
    assert_eq!(desk.shell.question(), None);
}

/// Whatever is in the file, and also without one, there is a language.
#[test]
fn the_language_is_english_unless_another_was_saved() {
    let saved = [
        (None, Lang::English),
        (Some(&b"en"[..]), Lang::English),
        (Some(b"es"), Lang::Spanish),
        (Some(b"fr"), Lang::French),
        (Some(b""), Lang::English),
        (Some(b"de"), Lang::English),
        (Some(b"fr and much more than that"), Lang::English),
    ];
    for (code, lang) in saved {
        let mut desk = Desk::new(&[("A", Good)]);
        assert_eq!(desk.shell.lang(), Lang::English);
        desk.machine.language = code.map(Into::into);
        desk.shell.restore_language(&mut desk.machine);
        assert_eq!(desk.shell.lang(), lang, "{code:?}");
        assert_eq!(desk.machine.language_saves, 0);
    }
}

#[test]
fn a_chosen_language_is_used_at_once_and_saved() {
    let mut desk = Desk::new(&[("A", Good)]);
    let choose = |desk: &mut Desk, lang| {
        desk.shell.take_changed();
        desk.click(Target::Settings(settings::Hit::Language(lang)));
        assert!(desk.shell.take_changed());
        assert_eq!(desk.shell.lang(), lang);
    };
    desk.click(Target::Strip(Hit::System));
    desk.click(Target::MenuRow(2));
    let section = settings::Hit::Section(Section::Language);
    desk.click(Target::Settings(section));
    choose(&mut desk, Lang::French);
    assert_eq!(desk.machine.language.as_deref(), Some(&b"fr"[..]));
    // The same one again is not written again.
    choose(&mut desk, Lang::French);
    assert_eq!(desk.machine.language_saves, 1);
    // The keys go round.
    for (lang, code) in [(Lang::English, b"en"), (Lang::Spanish, b"es")] {
        desk.type_key(sys::KEY_ENTER);
        assert_eq!(desk.shell.lang(), lang);
        assert_eq!(desk.machine.language.as_deref(), Some(&code[..]));
    }

    // A disk that fails: the person has it now, and knows about the next start.
    desk.machine.language_errno = sys::EIO;
    choose(&mut desk, Lang::English);
    let failed = Notice::CannotSaveLanguage(sys::EIO);
    assert_eq!(desk.shell.notice(), Some(failed));
    desk.machine.language_errno = 0;
    choose(&mut desk, Lang::French);
    assert_eq!(desk.shell.notice(), None);
    // It stays when the tab closes.
    desk.type_key(sys::KEY_ESC);
    assert_eq!(desk.shell.lang(), Lang::French);

    let mut next = Desk::new(&[("A", Good)]);
    next.machine.language = desk.machine.language.clone();
    next.shell.restore_language(&mut next.machine);
    assert_eq!(next.shell.lang(), Lang::French);
}
