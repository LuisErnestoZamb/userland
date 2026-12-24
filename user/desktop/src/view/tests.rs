use super::*;
use crate::shell::System;
use userlib as sys;

/// Every program shows its window at once and never ends.
#[derive(Default)]
struct Obedient {
    pids: i64,
    inbox: Vec<u8>,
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
fn the_window_is_the_content_panel() {
    let expected = Client {
        x: 4,
        y: 70,
        width: 1272,
        height: 726,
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
