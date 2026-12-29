use super::*;
use crate::shell::System;
use userlib as sys;

/// Every program shows its window at once and never ends.
#[derive(Default)]
struct Obedient {
    pids: i64,
    inbox: Vec<u8>,
    steps: &'static str,
    ssh_stopped: bool,
}

impl System for Obedient {
    fn app_list(&mut self, out: &mut [u8]) -> i64 {
        let list = b"ONE\nTHREE\nTWO\n";
        out[..list.len()].copy_from_slice(list);
        list.len() as i64
    }
    fn spawn_path(&mut self, _: &[u8], _: &[u8]) -> i64 {
        self.pids += 1;
        self.pids
    }
    fn fs_grant(&mut self, _: u32, _: &[u8]) -> i64 {
        0
    }
    fn has_folder(&mut self, _: &[u8]) -> bool {
        true
    }
    fn waitpid(&mut self, _: u32) -> i64 {
        sys::EBUSY
    }
    fn kill(&mut self, _: u32) -> i64 {
        0
    }
    fn send(&mut self, pid: u32, message: &[u8]) -> i64 {
        let answer = message[0].to_ascii_lowercase();
        self.inbox.push(answer);
        self.inbox.extend(pid.to_le_bytes());
        message.len() as i64
    }
    fn receive(&mut self, out: &mut [u8]) -> i64 {
        let count = self.inbox.len();
        out[..count].copy_from_slice(&self.inbox);
        self.inbox.clear();
        count as i64
    }
    fn driver_info(&mut self, out: &mut [u8]) -> i64 {
        let names = ["Ethernet controller", "Multimedia audio controller"];
        for ((entry, name), state) in out.chunks_mut(80).zip(names).zip(2..) {
            entry[12] = state;
            entry[13..13 + name.len()].copy_from_slice(name.as_bytes());
        }
        160
    }
    fn power_off(&mut self) -> i64 {
        sys::EIO
    }
    /// It stops when it is asked to.
    fn sshd_state(&mut self, op: u64) -> i64 {
        self.ssh_stopped |= op == sys::SSHD_DISABLE;
        i64::from(op == sys::SSHD_QUERY && !self.ssh_stopped)
    }
    fn kernel_log_read(&mut self, seq: u64, out: &mut [u8]) -> i64 {
        if seq > 0 {
            return 0;
        }
        let texts = [
            "BOOT_OK",
            "hw: desktop: no `sshd3` module — no remote access",
        ];
        let long = "W".repeat(160);
        let mut written = 0;
        for (number, text) in (1u64..).zip(texts.into_iter().chain([&long[..]])) {
            let record = [
                &number.to_le_bytes()[..],
                &[text.len() as u8],
                text.as_bytes(),
            ]
            .concat();
            out[written..][..record.len()].copy_from_slice(&record);
            written += record.len();
        }
        written as i64
    }
    fn steplog_read(&mut self, out: &mut [u8]) -> i64 {
        out[..self.steps.len()].copy_from_slice(self.steps.as_bytes());
        self.steps.len() as i64
    }
    fn driver_retry(&mut self) -> i64 {
        0
    }
    fn load_language(&mut self, _: &mut [u8]) -> i64 {
        sys::ENOENT
    }
    fn save_language(&mut self, _: &[u8]) -> i64 {
        0
    }
    fn time(&mut self) -> i64 {
        0
    }
    fn print(&mut self, _: &str) {}
    fn close_menu(&mut self) {}
}

const SIZE: Size<Pixels> = Size {
    width: px(1280),
    height: px(800),
};

fn render(size: Size<Pixels>, scene: impl FnOnce(&mut Canvas<'_>)) -> Vec<u32> {
    let mut pixels = vec![0x00FF_00FF; (size.width.0 * size.height.0) as usize];
    scene(&mut Canvas::new(&mut pixels, size));
    pixels
}

/// With `UI_DUMP=<directory>` each picture is also written there, to look at.
fn dump(name: &str, size: Size<Pixels>, pixels: &[u32]) {
    let Some(directory) = std::env::var_os("UI_DUMP") else {
        return;
    };
    let mut file = format!("P6 {} {} 255\n", size.width.0, size.height.0).into_bytes();
    for pixel in pixels {
        file.extend(&pixel.to_be_bytes()[1..]);
    }
    std::fs::write(std::path::Path::new(&directory).join(name), file).unwrap();
}

fn with_tabs(count: u8) -> (Shell, Obedient) {
    let mut system = Obedient::default();
    let mut shell = Shell::new(client(SIZE));
    for row in 1..=count {
        shell.press(&mut system, Target::Strip(Hit::Plus));
        shell.key(&mut system, i64::from(b'0' + row));
        for _ in 0..4 {
            shell.take_changed();
            shell.poll(&mut system);
        }
        assert_eq!(shell.status(), None);
    }
    assert_eq!(shell.tabs().len(), usize::from(count));
    (shell, system)
}

#[test]
fn the_window_is_the_content_panel_without_the_band_below() {
    let expected = Client {
        x: 4,
        y: 70,
        width: 1272,
        height: 578,
    };
    assert_eq!(client(SIZE), expected);
}

/// Every pixel is painted, the home text is there only without tabs, and the
/// notice is on the toolbar row.
#[test]
fn each_state_paints_the_whole_desktop() {
    let (home, _) = with_tabs(0);
    let (mut open, mut system) = with_tabs(2);
    let picture = |shell: &Shell| render(SIZE, |canvas| paint(canvas, shell, None));
    let (home, opened) = (picture(&home), picture(&open));
    open.menu_failed(&mut system, sys::ENOMEM);
    let notice = picture(&open);
    open.press(&mut system, Target::Strip(Hit::Plus));
    open.key(&mut system, i64::from(b'3'));
    let opening = picture(&open);
    for (name, pixels) in [
        ("home", &home),
        ("open", &opened),
        ("notice", &notice),
        ("opening", &opening),
    ] {
        assert!(!pixels.contains(&0x00FF_00FF), "{name}");
        dump(&format!("{name}.ppm"), SIZE, pixels);
    }
    let row = |pixels: &[u32], from: usize, to: usize| pixels[from * 1280..to * 1280].to_vec();
    assert_ne!(row(&home, 300, 500), row(&opened, 300, 500));
    assert_ne!(row(&notice, 40, 70), row(&opened, 40, 70));
    assert_ne!(row(&opening, 40, 70), row(&opened, 40, 70));
    assert_ne!(row(&opening, 300, 500), row(&opened, 300, 500));
    assert_eq!(row(&notice, 70, 800), row(&opened, 70, 800));
    let middle = 400 * 1280;
    let content = widgets::SUNKEN.to_rgb();
    assert!(
        opened[middle + 4..middle + 1276]
            .iter()
            .all(|p| *p == content)
    );
}

#[test]
fn the_menu_is_above_the_strip_and_the_content() {
    let (mut shell, mut system) = with_tabs(1);
    let below = target(&shell, SIZE, 300, 60);
    assert_eq!(below, Target::Elsewhere);
    shell.press(&mut system, Target::Strip(Hit::Plus));
    let place = menu(&shell, SIZE);
    assert_eq!(place.rows().len(), 3);
    for (row, frame) in place.rows().iter().enumerate() {
        let (x, y) = (frame.origin.x.0 + 5, frame.origin.y.0 + 5);
        assert_eq!(target(&shell, SIZE, x, y), Target::MenuRow(row));
    }
    assert_eq!(target(&shell, SIZE, 30, 20), Target::Strip(Hit::Tab(0)));

    let size = place.frame.size;
    let scene = |selected| render(size, |canvas| paint_menu(canvas, &shell, &place, selected));
    let first = scene(0);
    assert!(!first.contains(&0x00FF_00FF));
    assert_ne!(first, scene(2));
    dump("menu.ppm", size, &first);
}

#[test]
fn the_system_menu_and_every_section_are_painted() {
    let (mut shell, mut system) = with_tabs(1);
    assert_eq!(
        target(&shell, SIZE, 1279, 0),
        Target::Strip(Hit::System),
        "the corner of the screen"
    );
    shell.press(&mut system, Target::Strip(Hit::System));
    let place = menu(&shell, SIZE);
    let rows = place.rows();
    assert_eq!(rows.len(), 3);
    let (x, y) = (rows[2].origin.x.0 + 5, rows[2].origin.y.0 + 5);
    let size = place.frame.size;
    let picture = render(size, |canvas| paint_menu(canvas, &shell, &place, 0));
    dump("system-menu.ppm", size, &picture);
    dump(
        "strip.ppm",
        SIZE,
        &render(SIZE, |canvas| paint(canvas, &shell, None)),
    );
    shell.press(&mut system, Target::MenuRow(0));
    assert_eq!(menu(&shell, SIZE).rows(), rows, "in the same place");
    let question = render(size, |canvas| paint_menu(canvas, &shell, &place, 2));
    dump("power-off.ppm", size, &question);
    assert_ne!(question, picture);
    shell.press(&mut system, Target::Strip(Hit::System));
    shell.press(&mut system, Target::Strip(Hit::System));
    let row = target(&shell, SIZE, x, y);
    assert_eq!(row, Target::MenuRow(2));
    let before = render(SIZE, |canvas| paint_strip(canvas, &shell, None));
    shell.press(&mut system, row);
    // On the strip they are a tab after the program's, and on the panel there
    // is no title nor another x.
    let strip = render(SIZE, |canvas| paint_strip(canvas, &shell, None));
    assert_ne!(strip, before);
    let slot = *layout(&shell, SIZE).tab(1).unwrap();
    let close = (slot.close.origin.x.0 + 5, slot.close.origin.y.0 + 5);
    let hit = target(&shell, SIZE, close.0, close.1);
    assert_eq!(hit, Target::Strip(Hit::Close(1)));
    let sections = settings::Place::new(free(&shell, SIZE)).sections;
    let (x, y) = (sections[2].origin.x.0 + 5, sections[2].origin.y.0 + 5);
    let logs = crate::settings::Hit::Section(crate::settings::Section::Logs);
    assert_eq!(target(&shell, SIZE, x, y), Target::Settings(logs));

    let mut pictures = Vec::new();
    for (name, on) in [("ssh", true), ("drivers", false), ("logs", true)] {
        pictures.push(render(SIZE, |canvas| paint(canvas, &shell, None)));
        if on {
            shell.key(&mut system, sys::KEY_ENTER);
            shell.poll(&mut system);
            pictures.push(render(SIZE, |canvas| paint(canvas, &shell, None)));
        }
        dump(&format!("{name}.ppm"), SIZE, pictures.last().unwrap());
        shell.key(&mut system, sys::KEY_DOWN);
    }
    for (at, picture) in pictures.iter().enumerate() {
        assert!(!picture.contains(&0x00FF_00FF));
        assert!(!pictures[..at].contains(picture), "{at}");
    }
}

const STEPS: &str = concat!(
    "listo    Cuenta verificada\n",
    "         Enviando la lista de dispositivos sin driver...\n",
    "listo    Lista enviada (3 dispositivos)\n",
    "         Descargando el driver de Audio (version 8)...\n",
    "         Comprobando la firma...\n",
    "error    Rechazado: Red inalambrica, la firma no es valida\n",
    "en curso Esperando al servicio, nuevo intento en 60 s\n",
);

/// At each size: over the home screen, below a program and below the settings,
/// and nothing of it while the log is empty.
#[test]
fn the_panel_says_what_the_system_does() {
    for (width, height) in [(864, 600), (1024, 768), (1280, 800)] {
        let size = Size {
            width: px(width),
            height: px(height),
        };
        let mut system = Obedient::default();
        let mut shell = Shell::new(client(size));
        let picture = |shell: &Shell| render(size, |canvas| paint(canvas, shell, None));
        let band = |pixels: &[u32]| {
            let top = steps::Place::new(size).frame.origin.y.0;
            pixels[(top * width) as usize..].to_vec()
        };
        let retry = steps::Place::new(size).retry.origin;
        let (x, y) = (retry.x.0 + 5, retry.y.0 + 5);
        let quiet = picture(&shell);
        assert_eq!(target(&shell, size, x, y), Target::Elsewhere);

        system.steps = STEPS;
        shell.poll(&mut system);
        let home = picture(&shell);
        assert_ne!(band(&home), band(&quiet));
        assert_eq!(target(&shell, size, x, y), Target::Retry);
        let corner = target(&shell, size, width - 1, 0);
        assert_eq!(corner, Target::Strip(Hit::System));

        shell.press(&mut system, Target::Retry);
        let retrying = picture(&shell);
        assert_eq!(band(&retrying), band(&home));
        assert_ne!(retrying, home, "the notice");

        shell.press(&mut system, Target::Strip(Hit::Plus));
        shell.key(&mut system, i64::from(b'1'));
        for _ in 0..4 {
            shell.take_changed();
            shell.poll(&mut system);
        }
        let program = picture(&shell);
        assert_eq!(band(&program), band(&home));
        shell.press(&mut system, Target::Strip(Hit::System));
        shell.press(&mut system, Target::MenuRow(2));
        let settings = picture(&shell);
        assert_eq!(band(&settings), band(&home));
        for (name, pixels) in [
            ("home", &home),
            ("retrying", &retrying),
            ("program", &program),
            ("settings", &settings),
        ] {
            assert!(!pixels.contains(&0x00FF_00FF), "{name}");
            dump(&format!("steps-{name}-{width}.ppm"), size, pixels);
        }
    }
}

/// The question is on the desktop itself, and only its buttons take a click.
#[test]
fn the_question_about_a_folder_is_painted() {
    use user_app::protocol::{Folder, Message, ToShell};
    let (mut shell, mut system) = with_tabs(1);
    let before = render(SIZE, |canvas| paint(canvas, &shell, None));
    let pid = shell.tabs().active().unwrap().pid.unwrap();
    let folder = Folder::Documents;
    let ask = ToShell::Ask { pid, folder }.encode();
    system.inbox.extend(ask.as_bytes());
    shell.poll(&mut system);
    // The program has hidden its window.
    shell.poll(&mut system);
    let place = permission::Place::new(free(&shell, SIZE));
    let origin = place.buttons[0].origin;
    let (x, y) = (origin.x.0 + 5, origin.y.0 + 5);
    let once = Target::Permission(crate::permission::Button::Once);
    assert_eq!(target(&shell, SIZE, x, y), once);
    assert_eq!(target(&shell, SIZE, x, y - 20), Target::Elsewhere);
    let asked = render(SIZE, |canvas| paint(canvas, &shell, None));
    assert_ne!(asked, before);
    assert!(!asked.contains(&0x00FF_00FF));
    dump("question.ppm", SIZE, &asked);
    shell.press(&mut system, once);
    assert_eq!(target(&shell, SIZE, x, y), Target::Elsewhere);
}

/// Everything the desktop paints itself is another picture in each language.
#[test]
fn every_part_is_painted_in_each_language() {
    use crate::settings::{Hit as InSettings, Section};
    let mut all: Vec<Vec<Vec<u32>>> = Vec::new();
    for lang in Lang::ALL {
        let mut system = Obedient {
            steps: STEPS,
            ..Obedient::default()
        };
        let mut shell = Shell::new(client(SIZE));
        shell.press(&mut system, Target::Strip(Hit::System));
        shell.press(&mut system, Target::MenuRow(2));
        let choose = |section| Target::Settings(InSettings::Section(section));
        shell.press(&mut system, choose(Section::Language));
        let place = settings::Place::new(free(&shell, SIZE));
        let row = place.languages[lang as usize].origin;
        let row = target(&shell, SIZE, row.x.0 + 5, row.y.0 + 5);
        assert_eq!(row, Target::Settings(InSettings::Language(lang)));
        shell.press(&mut system, row);
        shell.poll(&mut system);

        let picture = |shell: &Shell| render(SIZE, |canvas| paint(canvas, shell, None));
        let mut pictures = vec![("language", picture(&shell))];
        for (name, section) in [
            ("ssh", Section::Ssh),
            ("drivers", Section::Drivers),
            ("logs", Section::Logs),
        ] {
            shell.press(&mut system, choose(section));
            pictures.push((name, picture(&shell)));
        }
        shell.press(&mut system, Target::Strip(Hit::Close(0)));
        pictures.push(("home", picture(&shell)));
        for (name, picture) in &pictures {
            assert!(!picture.contains(&0x00FF_00FF));
            dump(&format!("{name}-{}.ppm", lang.code()), SIZE, picture);
        }
        let mut pictures: Vec<_> = pictures.into_iter().map(|(_, picture)| picture).collect();
        shell.press(&mut system, Target::Strip(Hit::System));
        for _ in 0..2 {
            let place = menu(&shell, SIZE);
            let size = place.frame.size;
            pictures.push(render(size, |canvas| paint_menu(canvas, &shell, &place, 0)));
            shell.press(&mut system, Target::MenuRow(0));
        }
        for other in &all {
            for (at, (one, two)) in pictures.iter().zip(other).enumerate() {
                assert_ne!(one, two, "{lang:?}: picture {at}");
            }
        }
        all.push(pictures);
    }
}
