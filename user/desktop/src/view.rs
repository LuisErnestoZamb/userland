//! What the desktop looks like: the strip, the toolbar row, the home screen
//! and the menu. The painter and the hit test share one geometry.

use user_app::Text;
use user_app::protocol::Client;
use user_gpui::tab_strip::{self, Hit, Layout, MAX_ROWS, MAX_TABS, Menu, MenuEntry, Tab, TabIcon};
use user_gpui::text::{BODY_PX, LINE_HEIGHT, TITLE_PX};
use user_gpui::{Bounds, Canvas, Pixels, Point, Rgba, Size, px, widgets};

use crate::notice::Status;
use crate::programs::Title;
use crate::shell::{Shell, Target};

const HOME_TITLE: &str = "No hay ningún programa abierto";
const HOME_HELP: &str = "Haz clic en + para ver los programas, o pulsa del 1 al 9 para abrir uno.";
const TAB_HINT: &str = "Tab: pestaña siguiente";
const NO_PROGRAMS: &str = "No hay programas";
const OPEN: &str = "abierto";

/// Where the programs' windows go on a desktop of this size.
pub fn client(size: Size<Pixels>) -> Client {
    let content = tab_strip::content(size);
    let part = |value: Pixels| u16::try_from(value.0).unwrap_or(0);
    Client {
        x: part(content.origin.x),
        y: part(content.origin.y),
        width: part(content.size.width),
        height: part(content.size.height),
    }
}

fn layout(shell: &Shell, size: Size<Pixels>) -> Layout {
    Layout::new(size.width.0, shell.tabs().len())
}

/// The menu's place on the desktop.
pub fn menu(shell: &Shell, size: Size<Pixels>) -> Menu {
    Menu::new(size.width.0, &layout(shell, size), shell.programs().len())
}

/// The size of a menu with this many rows.
pub fn menu_size(size: Size<Pixels>, rows: usize) -> Size<Pixels> {
    let strip = Layout::new(size.width.0, 0);
    Menu::new(size.width.0, &strip, rows).frame.size
}

/// What is under the pointer. The menu, while it is open, is above the rest.
pub fn target(shell: &Shell, size: Size<Pixels>, x: i32, y: i32) -> Target {
    if shell.menu().is_some()
        && let Some(row) = menu(shell, size).row_at(x, y)
    {
        return Target::MenuRow(row);
    }
    match layout(shell, size).hit(x, y) {
        Some(hit) => Target::Strip(hit),
        None => Target::Elsewhere,
    }
}

/// Paint the strip alone, for a pointer that moved onto something else.
pub fn paint_strip(canvas: &mut Canvas<'_>, shell: &Shell, hover: Option<Hit>) {
    let titles: [Option<Title>; MAX_TABS] =
        core::array::from_fn(|index| shell.tabs().get(index).map(|tab| tab.name.title()));
    let tabs = titles.each_ref().map(|title| program(title.as_ref()));
    tab_strip::paint(
        canvas,
        &layout(shell, canvas.size()),
        &tabs[..shell.tabs().len()],
        shell.tabs().active_index(),
        hover,
        shell.menu().is_some(),
    );
}

/// Paint the whole desktop. A program's window covers the content panel.
pub fn paint(canvas: &mut Canvas<'_>, shell: &Shell, hover: Option<Hit>) {
    paint_strip(canvas, shell, hover);
    let panel = tab_strip::content(canvas.size());
    canvas.fill_rect(panel, widgets::SUNKEN);
    let hint = if shell.tabs().len() > 1 { TAB_HINT } else { "" };
    // The most urgent one: a program that is about to be ended.
    let text = match (shell.status(), shell.notice(), shell.tabs().active()) {
        (Some(slow @ Status::Slow(_)), ..) => Text::<160>::of(format_args!("{slow}")),
        (_, Some(notice), _) => Text::of(format_args!("{notice}")),
        (Some(opening), ..) => Text::of(format_args!("{opening}")),
        (None, None, Some(tab)) => Text::of(format_args!("{}", tab.name.title())),
        (None, None, None) => Text::new(),
    };
    tab_strip::paint_toolbar(canvas, "", text.as_str(), hint);
    match shell.tabs().active() {
        None => {
            paint_line(canvas, panel, -2, HOME_TITLE, widgets::TEXT, TITLE_PX);
            paint_line(canvas, panel, 0, HOME_HELP, widgets::MUTED, BODY_PX);
        }
        // The panel is in sight until the program shows its window.
        Some(tab) if !tab.opened => {
            let text = Text::<64>::of(format_args!("{}", Status::Opening(tab.name)));
            paint_line(canvas, panel, 0, text.as_str(), widgets::MUTED, TITLE_PX);
        }
        Some(_) => {}
    }
    tab_strip::frame_content(canvas);
}

/// Paint a text centred in the panel, `row` lines below its middle.
fn paint_line(
    canvas: &mut Canvas<'_>,
    panel: Bounds<Pixels>,
    row: i32,
    text: &str,
    ink: Rgba,
    size: u8,
) {
    let width = canvas.measure_text_sized(text, size) as i32;
    let at = Point {
        x: px(panel.origin.x.0 + (panel.size.width.0 - width) / 2),
        y: px(panel.origin.y.0 + panel.size.height.0 / 2 + row * LINE_HEIGHT),
    };
    canvas.draw_text_sized(at, text, ink, widgets::SUNKEN, size);
}

/// Paint the menu on a surface of its own.
pub fn paint_menu(canvas: &mut Canvas<'_>, shell: &Shell, menu: &Menu, selected: usize) {
    let menu = menu.on_own_surface();
    tab_strip::paint_menu_surface(canvas, &menu);
    if shell.programs().is_empty() {
        return tab_strip::paint_menu_note(canvas, &menu, NO_PROGRAMS);
    }
    let titles: [Option<Title>; MAX_ROWS] =
        core::array::from_fn(|row| shell.programs().get(row).map(|name| name.title()));
    let entries: [MenuEntry<'_>; MAX_ROWS] = core::array::from_fn(|row| {
        let name = shell.programs().get(row);
        let open = shell.tabs().iter().any(|tab| Some(tab.name) == name);
        MenuEntry {
            tab: program(titles[row].as_ref()),
            state: if open { OPEN } else { "" },
        }
    });
    let count = shell.programs().len();
    tab_strip::paint_menu_rows(canvas, &menu, &entries[..count], selected);
}

/// Every program looks the same: the desktop knows none by name.
fn program(title: Option<&Title>) -> Tab<'_> {
    Tab {
        title: title.map_or("", Title::as_str),
        icon: TabIcon::Program,
    }
}

#[cfg(test)]
mod tests;
