//! The settings window. It is painted on the desktop, whose panel is free while
//! it is open: the kernel gives a process no surface of this size besides.

use user_app::Text;
use user_gpui::shape::area;
use user_gpui::text::{BODY_PX, CAPTION_PX, LINE_HEIGHT, TITLE_PX};
use user_gpui::widgets::{self, State, ToolbarButton};
use user_gpui::{Bounds, Canvas, Pixels, Point, Rgba, px};

use super::UNAVAILABLE;
use crate::settings::{Hit, LOG_LINES, Section, Settings, Ssh};

const TITLE: &str = "Configuración";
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

const MAX_W: i32 = 900;
const MAX_H: i32 = 480;
const MARGIN: i32 = 24;
const TITLE_H: i32 = 40;
const MENU_W: i32 = 180;
const ROW_H: i32 = 36;
const PAD: i32 = 20;
const CLOSE: i32 = 24;
const SWITCH_W: i32 = 40;
const SWITCH_H: i32 = 22;
const RADIUS: i32 = 8;

/// The window's rectangles on the desktop.
pub struct Place {
    pub frame: Bounds<Pixels>,
    pub close: Bounds<Pixels>,
    pub sections: [Bounds<Pixels>; Section::ALL.len()],
    pub switch: Bounds<Pixels>,
    /// What the section on the right has for itself.
    body: Bounds<Pixels>,
}

impl Place {
    /// In the middle of `panel`.
    pub fn new(panel: Bounds<Pixels>) -> Self {
        let (panel_w, panel_h) = (panel.size.width.0, panel.size.height.0);
        let width = (panel_w - 2 * MARGIN).min(MAX_W);
        let height = (panel_h - 2 * MARGIN).min(MAX_H);
        let x = panel.origin.x.0 + (panel_w - width) / 2;
        let y = panel.origin.y.0 + (panel_h - height) / 2;
        let close_inset = (TITLE_H - CLOSE) / 2;
        let body_x = x + MENU_W + PAD;
        let body_y = y + TITLE_H + PAD;
        let body_w = x + width - PAD - body_x;
        Place {
            frame: area(x, y, width, height),
            close: area(
                x + width - close_inset - CLOSE,
                y + close_inset,
                CLOSE,
                CLOSE,
            ),
            sections: core::array::from_fn(|row| {
                let top = y + TITLE_H + 8 + row as i32 * ROW_H;
                area(x + 8, top, MENU_W - 16, ROW_H)
            }),
            switch: area(body_x + body_w - SWITCH_W, body_y, SWITCH_W, SWITCH_H),
            body: area(body_x, body_y, body_w, y + height - PAD - body_y),
        }
    }

    /// What is at `(x, y)`; `None` outside the window.
    pub fn hit(&self, section: Section, x: i32, y: i32) -> Option<Hit> {
        let on = |frame: Bounds<Pixels>| frame.contains(px(x), px(y));
        if !on(self.frame) {
            return None;
        }
        if on(self.close) {
            return Some(Hit::Close);
        }
        if let Some(row) = self.sections.iter().position(|row| on(*row)) {
            return Some(Hit::Section(Section::ALL[row]));
        }
        if section != Section::Drivers && on(self.switch) {
            return Some(Hit::Switch);
        }
        Some(Hit::Inside)
    }
}

pub fn paint(canvas: &mut Canvas<'_>, settings: &Settings, panel: Bounds<Pixels>) {
    let place = Place::new(panel);
    let frame = place.frame;
    let (x, y) = (frame.origin.x.0, frame.origin.y.0);
    let (width, height) = (frame.size.width.0, frame.size.height.0);
    canvas.fill_rounded(frame, RADIUS, RADIUS, widgets::RAISED);
    let below = area(x, y + TITLE_H, width, height - TITLE_H);
    canvas.fill_rounded(below, 0, RADIUS, widgets::PANEL);
    canvas.fill_rect(area(x, y + TITLE_H, width, 1), widgets::BORDER);
    let rule = area(x + MENU_W, y + TITLE_H, 1, height - TITLE_H);
    canvas.fill_rect(rule, widgets::BORDER);
    canvas.stroke_rounded(frame, RADIUS, widgets::BORDER);

    let title = Label::new(widgets::TEXT, widgets::RAISED, TITLE_PX);
    title.paint(canvas, x + PAD, y + 11, TITLE);
    let cross = Label::new(widgets::TEXT, widgets::RAISED, TITLE_PX);
    let cross_w = canvas.measure_text_sized("×", TITLE_PX) as i32;
    let cross_x = place.close.origin.x.0 + (CLOSE - cross_w) / 2;
    cross.paint(canvas, cross_x, y + 11, "×");

    for (row, section) in place.sections.into_iter().zip(Section::ALL) {
        let (ink, ground) = if section == settings.section() {
            canvas.fill_rounded(row, 5, 5, widgets::CHIP_ACTIVE);
            (widgets::TEXT, widgets::CHIP_ACTIVE)
        } else {
            (widgets::MUTED, widgets::PANEL)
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

/// Text in one colour, ground and size.
struct Label {
    ink: Rgba,
    ground: Rgba,
    size: u8,
}

const BODY: Label = Label::new(widgets::TEXT, widgets::PANEL, BODY_PX);
const NOTE: Label = Label::new(widgets::MUTED, widgets::PANEL, CAPTION_PX);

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
        canvas.fill_rect(rest, widgets::PANEL);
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
    canvas.fill_rect(text, widgets::SUNKEN);
    canvas.stroke_rect(text, widgets::BORDER);
    let (x, y) = (text.origin.x.0 + 8, top + 6);
    let label = Label::new(widgets::MUTED, widgets::SUNKEN, CAPTION_PX);
    let lines = settings.log().lines();
    if !settings.follow_log() {
        return label.paint(canvas, x, y, LOG_OFF);
    }
    if lines.is_empty() {
        return label.paint(canvas, x, y, NO_LOG);
    }
    let fit = ((text.size.height.0 - 12) / LINE_HEIGHT).clamp(1, LOG_LINES as i32) as usize;
    let last = &lines[lines.len().saturating_sub(fit)..];
    for (row, line) in last.iter().enumerate() {
        let line = fitting(canvas, line.as_str(), text.size.width.0 - 16);
        label.paint(canvas, x, y + row as i32 * LINE_HEIGHT, line);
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
    use user_gpui::tab_strip;

    /// On the narrowest desktop and on the largest one.
    #[test]
    fn every_part_is_inside_the_window_and_answers() {
        for (width, height) in [(864, 600), (1280, 800)] {
            let size = area(0, 0, width, height).size;
            // With and without the panel that says what the system does.
            for panel in [tab_strip::content(size), steps::Place::new(size).above] {
                let place = Place::new(panel);
                assert_eq!(panel.intersection(place.frame), Some(place.frame));
                let at = |frame: Bounds<Pixels>, section| {
                    assert_eq!(place.frame.intersection(frame), Some(frame));
                    place.hit(section, frame.origin.x.0 + 2, frame.origin.y.0 + 2)
                };
                for (row, section) in place.sections.into_iter().zip(Section::ALL) {
                    assert_eq!(at(row, Section::Ssh), Some(Hit::Section(section)));
                }
                assert_eq!(at(place.close, Section::Ssh), Some(Hit::Close));
                assert_eq!(at(place.switch, Section::Logs), Some(Hit::Switch));
                assert_eq!(at(place.switch, Section::Drivers), Some(Hit::Inside));
                assert_eq!(place.hit(Section::Ssh, 0, height - 1), None);
            }
        }
    }

    #[test]
    fn the_texts_fit_the_narrowest_window() {
        let body = Place::new(tab_strip::content(area(0, 0, 864, 600).size))
            .body
            .size
            .width
            .0;
        let font = user_gpui::AaFont::embedded().unwrap();
        for note in [SSH_RUNNING, SSH_STOPPED, SSH_UNAVAILABLE] {
            assert!(font.measure(note, CAPTION_PX) <= body);
        }
        assert!(font.measure(FETCH_KEY, CAPTION_PX) <= 150);
        assert!(172 + font.measure(FETCH_NOTE, CAPTION_PX) <= body);
        assert!(font.measure(LOG_SWITCH, BODY_PX) <= body - SWITCH_W);
    }
}
