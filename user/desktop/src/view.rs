//! What the desktop looks like: the strip, the toolbar row, the home screen
//! and the menu. The painter and the hit test share one geometry.

use user_app::Text;
use user_app::protocol::Client;
use user_gpui::tab_strip::{self, Hit, Layout, MAX_ROWS, MAX_TABS, Menu, MenuEntry, TabIcon};
use user_gpui::text::{BODY_PX, LINE_HEIGHT, TITLE_PX};
use user_gpui::{Bounds, Canvas, Pixels, Point, Rgba, Size, px, widgets};

use crate::notice::Status;
use crate::programs::{Row, Title};
use crate::shell::{MenuKind, Shell, Target};
use crate::system_menu::{PowerOffItem, SystemItem};
use crate::tabs::{Content, Tab};

pub mod permission;
pub mod settings;
pub mod steps;

const HOME_TITLE: &str = "No hay ningún programa abierto";
const HOME_HELP: &str = "Haz clic en + para ver los programas, o pulsa del 1 al 9 para abrir uno.";
const TAB_HINT: &str = "Tab: pestaña siguiente";
const NO_PROGRAMS: &str = "No hay programas";
const OPEN: &str = "abierto";
const MORE: &str = "Más programas";
const UNAVAILABLE: &str = "no disponible";
/// The settings' tab, called as in the menu that opens it.
const SETTINGS: tab_strip::Tab<'_> = tab_strip::Tab {
    title: SystemItem::Settings.title(),
    icon: SystemItem::Settings.icon(),
};

/// Where the programs' windows go on a desktop of this size.
pub fn client(size: Size<Pixels>) -> Client {
    let content = steps::Place::new(size).above;
    let part = |value: Pixels| u16::try_from(value.0).unwrap_or(0);
    Client {
        x: part(content.origin.x),
        y: part(content.origin.y),
        width: part(content.size.width),
        height: part(content.size.height),
    }
}

/// Where the active tab goes, or without tabs the home screen, which has the
/// whole content panel while the system has nothing to say.
fn free(shell: &Shell, size: Size<Pixels>) -> Bounds<Pixels> {
    if !shell.tabs().is_empty() || !shell.steps().is_empty() {
        steps::Place::new(size).above
    } else {
        tab_strip::content(size)
    }
}

fn layout(shell: &Shell, size: Size<Pixels>) -> Layout {
    let tabs = shell.tabs();
    Layout::new(size.width.0, tabs.len(), tabs.active_index())
}

/// The menu's place on the desktop.
pub fn menu(shell: &Shell, size: Size<Pixels>) -> Menu {
    match shell.menu_kind() {
        Some(MenuKind::System | MenuKind::PowerOff) => {
            Menu::system(size.width.0, shell.menu_rows())
        }
        _ => Menu::new(size.width.0, &layout(shell, size), shell.menu_rows()),
    }
}

/// The size of a menu with this many rows.
pub fn menu_size(size: Size<Pixels>, rows: usize) -> Size<Pixels> {
    let strip = Layout::new(size.width.0, 0, None);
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
        None if shell.steps().can_retry()
            && steps::Place::new(size).retry.contains(px(x), px(y)) =>
        {
            Target::Retry
        }
        None if let Some(button) = shell
            .question()
            .and_then(|_| permission::Place::new(free(shell, size)).hit(x, y)) =>
        {
            Target::Permission(button)
        }
        None => shell
            .settings()
            .and_then(|state| settings::Place::new(free(shell, size)).hit(state.section(), x, y))
            .map_or(Target::Elsewhere, Target::Settings),
    }
}

/// Paint the strip alone, for a pointer that moved onto something else.
pub fn paint_strip(canvas: &mut Canvas<'_>, shell: &Shell, hover: Option<Hit>) {
    let titles: [Option<Title>; MAX_TABS] = core::array::from_fn(|index| {
        let name = shell.tabs().get(index)?.program()?;
        Some(name.title())
    });
    // Of the tabs there are, only the settings' is not a program's.
    let tabs = titles.each_ref().map(|title| match title {
        Some(title) => program(Some(title)),
        None => SETTINGS,
    });
    let layout = layout(shell, canvas.size());
    tab_strip::paint(
        canvas,
        &layout,
        &tabs[..shell.tabs().len()],
        shell.tabs().active_index(),
        hover,
        shell.menu_kind() == Some(MenuKind::Programs),
    );
    if let Some(MenuKind::System | MenuKind::PowerOff) = shell.menu_kind() {
        tab_strip::paint_system_open(canvas, &layout);
    }
}

/// Paint the whole desktop. A program's window covers the content panel.
pub fn paint(canvas: &mut Canvas<'_>, shell: &Shell, hover: Option<Hit>) {
    paint_strip(canvas, shell, hover);
    let content = tab_strip::content(canvas.size());
    let panel = free(shell, canvas.size());
    canvas.fill_rect(content, tab_strip::SURROUND);
    canvas.fill_rect(panel, widgets::SUNKEN);
    if !shell.steps().is_empty() {
        steps::paint(canvas, shell.steps());
    }
    let hint = if shell.tabs().len() > 1 { TAB_HINT } else { "" };
    // The most urgent one: a program that is about to be ended.
    let text = match (shell.status(), shell.notice(), shell.tabs().active()) {
        (Some(slow @ Status::Slow(_)), ..) => Text::<160>::of(format_args!("{slow}")),
        (_, Some(notice), _) => Text::of(format_args!("{notice}")),
        (Some(opening), ..) => Text::of(format_args!("{opening}")),
        (None, None, Some(tab)) => match tab.program() {
            Some(name) => Text::of(format_args!("{}", name.title())),
            None => Text::of(format_args!("{}", SETTINGS.title)),
        },
        (None, None, None) => Text::new(),
    };
    tab_strip::paint_toolbar(canvas, "", text.as_str(), hint);
    match shell.tabs().active() {
        None => {
            paint_line(canvas, panel, -2, HOME_TITLE, widgets::TEXT, TITLE_PX);
            paint_line(canvas, panel, 0, HOME_HELP, widgets::MUTED, BODY_PX);
        }
        // The panel is in sight until the program shows its window.
        Some(Tab {
            content: Content::Program(name),
            opened: false,
            ..
        }) => {
            let text = Text::<64>::of(format_args!("{}", Status::Opening(name)));
            paint_line(canvas, panel, 0, text.as_str(), widgets::MUTED, TITLE_PX);
        }
        Some(_) => {
            if let Some(state) = shell.settings() {
                settings::paint(canvas, state, panel);
            } else if let Some(question) = shell.question() {
                permission::paint(canvas, &question, panel);
            }
        }
    }
    frame(canvas, panel);
}

/// The margins, and the corners of the programs' part and of the panel below.
fn frame(canvas: &mut Canvas<'_>, panel: Bounds<Pixels>) {
    tab_strip::frame_content(canvas);
    if panel != tab_strip::content(canvas.size()) {
        for part in [panel, steps::Place::new(canvas.size()).frame] {
            canvas.round_off(part, tab_strip::CONTENT_RADIUS, tab_strip::SURROUND);
        }
    }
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
    if shell.menu_kind() == Some(MenuKind::System) {
        let entries = SystemItem::ALL.map(|item| MenuEntry {
            tab: tab_strip::Tab {
                title: item.title(),
                icon: item.icon(),
            },
            state: if item.is_available() { "" } else { UNAVAILABLE },
        });
        return tab_strip::paint_menu_rows(canvas, &menu, &entries, selected);
    }
    if shell.menu_kind() == Some(MenuKind::PowerOff) {
        let entries = PowerOffItem::ALL.map(|item| MenuEntry {
            tab: tab_strip::Tab {
                title: item.title(),
                icon: item.icon(),
            },
            state: "",
        });
        return tab_strip::paint_menu_rows(canvas, &menu, &entries, selected);
    }
    if shell.programs().is_empty() {
        return tab_strip::paint_menu_note(canvas, &menu, NO_PROGRAMS);
    }
    let titles: [Option<Title>; MAX_ROWS] = core::array::from_fn(|row| match shell.menu_row(row) {
        Some(Row::Open(name)) => Some(name.title()),
        _ => None,
    });
    let entries: [MenuEntry<'_>; MAX_ROWS] = core::array::from_fn(|row| {
        let open = |name| shell.tabs().iter().any(|tab| tab.program() == Some(name));
        match shell.menu_row(row) {
            Some(Row::More) => MenuEntry {
                tab: tab_strip::Tab {
                    title: MORE,
                    icon: TabIcon::Program,
                },
                state: "",
            },
            Some(Row::Open(name)) if open(name) => MenuEntry {
                tab: program(titles[row].as_ref()),
                state: OPEN,
            },
            _ => MenuEntry {
                tab: program(titles[row].as_ref()),
                state: "",
            },
        }
    });
    tab_strip::paint_menu_rows(canvas, &menu, &entries[..shell.menu_rows()], selected);
}

/// Every program looks the same: the desktop knows none by name.
fn program(title: Option<&Title>) -> tab_strip::Tab<'_> {
    tab_strip::Tab {
        title: title.map_or("", Title::as_str),
        icon: TabIcon::Program,
    }
}

#[cfg(test)]
mod tests;
