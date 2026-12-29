//! What the settings' tab shows. It is painted on the desktop itself, in the
//! place where the other tabs have their program's window.

use user_app::Text;
use user_gpui::shape::area;
use user_gpui::text::{BODY_PX, CAPTION_PX, LINE_HEIGHT};
use user_gpui::widgets::{self, State, ToolbarButton};
use user_gpui::{Bounds, Canvas, Pixels, Point, Rgba, px};

use super::UNAVAILABLE;
use crate::settings::{Hit, LOG_LINES, Section, Settings, Ssh};

const SSH_SWITCH: &str = "Habilitar";
const SSH_RUNNING: &str = "En marcha, en el puerto 2222";
const SSH_STOPPED: &str = "Detenido hasta el próximo arranque";
const SSH_UNAVAILABLE: &str = "Este sistema ha arrancado sin servidor SSH";
const FETCH_KEY: &str = "Traer clave pública";
const FETCH_NOTE: &str = "Disponible cuando la cuenta tenga clave";
const LOG_SWITCH: &str = "Mostrar registro en tiempo real";
const NO_LOG: &str = "Sin líneas todavía";
const LOG_OFF: &str = "El registro está desactivado";
const NO_DEVICES: &str = "No hay dispositivos";

const MENU_W: i32 = 180;
const ROW_H: i32 = 36;
const PAD: i32 = 20;
/// Widest a section is, so that a switch stays near its text.
const MAX_BODY_W: i32 = 680;
const SWITCH_W: i32 = 40;
const SWITCH_H: i32 = 22;

/// The rectangles of the tab's parts on the desktop.
pub struct Place {
    pub sections: [Bounds<Pixels>; Section::ALL.len()],
    pub switch: Bounds<Pixels>,
    /// What the section on the right has for itself.
    body: Bounds<Pixels>,
}

impl Place {
    /// On the whole of `panel`.
    pub fn new(panel: Bounds<Pixels>) -> Self {
        let (x, y) = (panel.origin.x.0, panel.origin.y.0);
        let (body_x, body_y) = (x + MENU_W + PAD, y + PAD);
        let body_w = (panel.right().0 - PAD - body_x).min(MAX_BODY_W);
        Place {
            sections: core::array::from_fn(|row| {
                let top = y + 8 + row as i32 * ROW_H;
                area(x + 8, top, MENU_W - 16, ROW_H)
            }),
            switch: area(body_x + body_w - SWITCH_W, body_y, SWITCH_W, SWITCH_H),
            body: area(body_x, body_y, body_w, panel.bottom().0 - PAD - body_y),
        }
    }

    /// What is at `(x, y)`; `None` where a click does nothing.
    pub fn hit(&self, section: Section, x: i32, y: i32) -> Option<Hit> {
        let on = |frame: Bounds<Pixels>| frame.contains(px(x), px(y));
        if let Some(row) = self.sections.iter().position(|row| on(*row)) {
            return Some(Hit::Section(Section::ALL[row]));
        }
        (section != Section::Drivers && on(self.switch)).then_some(Hit::Switch)
    }
}

/// Paint the settings on `panel`, which has the colour [`GROUND`] already.
pub fn paint(canvas: &mut Canvas<'_>, settings: &Settings, panel: Bounds<Pixels>) {
    let place = Place::new(panel);
    let rule_x = panel.origin.x.0 + MENU_W;
    let rule = area(rule_x, panel.origin.y.0, 1, panel.size.height.0);
    canvas.fill_rect(rule, widgets::BORDER);

    for (row, section) in place.sections.into_iter().zip(Section::ALL) {
        let (ink, ground) = if section == settings.section() {
            canvas.fill_rounded(row, 5, 5, widgets::CHIP_ACTIVE);
            (widgets::TEXT, widgets::CHIP_ACTIVE)
        } else {
            (widgets::MUTED, GROUND)
        };
        let at = (row.origin.x.0 + 12, row.origin.y.0 + 10);
        Label::new(ink, ground, BODY_PX).paint(canvas, at.0, at.1, section.title());
    }
    match settings.section() {
        Section::Ssh => paint_ssh(canvas, &place, settings),
        Section::Drivers => paint_drivers(canvas, &place, settings),
        Section::Logs => paint_logs(canvas, &place, settings),
    }
}

/// The colour under every tab's content.
const GROUND: Rgba = widgets::SUNKEN;

/// Text in one colour, ground and size.
struct Label {
    ink: Rgba,
    ground: Rgba,
    size: u8,
}

const BODY: Label = Label::new(widgets::TEXT, GROUND, BODY_PX);
const NOTE: Label = Label::new(widgets::MUTED, GROUND, CAPTION_PX);

impl Label {
    const fn new(ink: Rgba, ground: Rgba, size: u8) -> Self {
        Label { ink, ground, size }
    }

    fn paint(&self, canvas: &mut Canvas<'_>, x: i32, y: i32, text: &str) {
        let at = Point { x: px(x), y: px(y) };
        canvas.draw_text_sized(at, text, self.ink, self.ground, self.size);
    }
}

fn paint_switch(canvas: &mut Canvas<'_>, place: &Place, text: &str, on: bool) {
    let (x, y) = (place.body.origin.x.0, place.body.origin.y.0);
    BODY.paint(canvas, x, y + 3, text);
    widgets::switch(canvas, place.switch, on);
}

fn paint_ssh(canvas: &mut Canvas<'_>, place: &Place, settings: &Settings) {
    let (x, y) = (place.body.origin.x.0, place.body.origin.y.0);
    let note = match settings.ssh() {
        Ssh::Running => SSH_RUNNING,
        Ssh::Stopped => SSH_STOPPED,
        Ssh::Unavailable => SSH_UNAVAILABLE,
    };
    if settings.ssh() == Ssh::Unavailable {
        BODY.paint(canvas, x, y + 3, SSH_SWITCH);
        let width = canvas.measure_text_sized(UNAVAILABLE, CAPTION_PX) as i32;
        NOTE.paint(canvas, place.body.right().0 - width, y + 4, UNAVAILABLE);
    } else {
        paint_switch(canvas, place, SSH_SWITCH, settings.ssh() == Ssh::Running);
    }
    NOTE.paint(canvas, x, y + 28, note);
    let button = area(x, y + 64, 160, 28);
    ToolbarButton::new(FETCH_KEY, State::Disabled, false).paint(canvas, button);
    NOTE.paint(canvas, button.right().0 + 12, y + 71, FETCH_NOTE);
}

fn paint_drivers(canvas: &mut Canvas<'_>, place: &Place, settings: &Settings) {
    let devices = settings.devices();
    let (x, y) = (place.body.origin.x.0, place.body.origin.y.0);
    if let Some(errno) = devices.errno() {
        let text = Text::<64>::of(format_args!(
            "No se pueden leer los dispositivos (error {errno})"
        ));
        return NOTE.paint(canvas, x, y, text.as_str());
    }
    if devices.all().is_empty() {
        return NOTE.paint(canvas, x, y, NO_DEVICES);
    }
    let fit = (place.body.size.height.0 / LINE_HEIGHT).max(1) as usize;
    let first = devices.first(fit);
    let state_x = x + place.body.size.width.0 - 90;
    for (row, device) in devices.all()[first..].iter().take(fit).enumerate() {
        let y = y + row as i32 * LINE_HEIGHT;
        BODY.paint(canvas, x, y, device.name());
        // Over the end of a name that is too long.
        let rest = area(
            state_x - 100,
            y,
            place.body.right().0 - state_x + 100,
            LINE_HEIGHT,
        );
        canvas.fill_rect(rest, GROUND);
        let ids = device.ids();
        Label {
            size: BODY_PX,
            ..NOTE
        }
        .paint(canvas, state_x - 90, y, ids.as_str());
        BODY.paint(canvas, state_x, y, device.state());
    }
    let list = area(
        x,
        y,
        place.body.size.width.0 + PAD / 2,
        place.body.size.height.0,
    );
    widgets::scrollbar(canvas, list, devices.all().len(), fit, first);
}

fn paint_logs(canvas: &mut Canvas<'_>, place: &Place, settings: &Settings) {
    paint_switch(canvas, place, LOG_SWITCH, settings.follow_log());
    let body = place.body;
    let top = body.origin.y.0 + 36;
    let text = area(
        body.origin.x.0,
        top,
        body.size.width.0,
        body.bottom().0 - top,
    );
    canvas.stroke_rect(text, widgets::BORDER);
    let (x, y) = (text.origin.x.0 + 8, top + 6);
    let lines = settings.log().lines();
    if !settings.follow_log() {
        return NOTE.paint(canvas, x, y, LOG_OFF);
    }
    if lines.is_empty() {
        return NOTE.paint(canvas, x, y, NO_LOG);
    }
    let fit = ((text.size.height.0 - 12) / LINE_HEIGHT).clamp(1, LOG_LINES as i32) as usize;
    let last = &lines[lines.len().saturating_sub(fit)..];
    for (row, line) in last.iter().enumerate() {
        let line = fitting(canvas, line.as_str(), text.size.width.0 - 16);
        NOTE.paint(canvas, x, y + row as i32 * LINE_HEIGHT, line);
    }
}

/// The start of `text` that is at most `width` wide.
fn fitting<'a>(canvas: &Canvas<'_>, text: &'a str, width: i32) -> &'a str {
    let mut end = 0;
    let mut used = 0;
    for (at, letter) in text.char_indices() {
        let next = at + letter.len_utf8();
        used += canvas.measure_text_sized(&text[at..next], CAPTION_PX) as i32;
        if used > width {
            break;
        }
        end = next;
    }
    &text[..end]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::steps;

    /// On the narrowest desktop and on the largest one.
    #[test]
    fn every_part_is_inside_the_tab_and_answers() {
        for (width, height) in [(864, 600), (1280, 800)] {
            let size = area(0, 0, width, height).size;
            let panel = steps::Place::new(size).above;
            let place = Place::new(panel);
            assert_eq!(panel.intersection(place.body), Some(place.body));
            let at = |frame: Bounds<Pixels>, section| {
                assert_eq!(panel.intersection(frame), Some(frame));
                place.hit(section, frame.origin.x.0 + 2, frame.origin.y.0 + 2)
            };
            for (row, section) in place.sections.into_iter().zip(Section::ALL) {
                assert_eq!(at(row, Section::Ssh), Some(Hit::Section(section)));
            }
            assert_eq!(at(place.switch, Section::Logs), Some(Hit::Switch));
            assert_eq!(at(place.switch, Section::Drivers), None);
            assert_eq!(at(place.body, Section::Ssh), None);
            assert_eq!(place.hit(Section::Ssh, 0, height - 1), None);
        }
    }

    #[test]
    fn the_texts_fit_the_narrowest_desktop() {
        let panel = steps::Place::new(area(0, 0, 864, 600).size).above;
        let body = Place::new(panel).body.size.width.0;
        let font = user_gpui::AaFont::embedded().unwrap();
        for note in [SSH_RUNNING, SSH_STOPPED, SSH_UNAVAILABLE] {
            assert!(font.measure(note, CAPTION_PX) <= body);
        }
        assert!(font.measure(FETCH_KEY, CAPTION_PX) <= 150);
        assert!(172 + font.measure(FETCH_NOTE, CAPTION_PX) <= body);
        assert!(font.measure(LOG_SWITCH, BODY_PX) <= body - SWITCH_W);
    }
}
