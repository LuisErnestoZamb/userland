//! The browser-style tab strip: one pure layout, its painter and its hit test.
//!
//! The strip is a near-black band. The active tab is a lighter shape with
//! rounded top corners and concave flares at its base; it has the toolbar
//! row's colour and no line under it, so tab and toolbar read as one surface.
//! Inactive tabs are flat on the band. The `+` button sits right after the
//! last tab and opens a [`Menu`]. Tabs are a list: any number up to
//! [`MAX_TABS`], none included, in the order the caller gives.
//!
//! [`Layout`] and [`Menu`] are the only source of geometry. The painter and
//! [`Layout::hit`] / [`Menu::row_at`] read the same rectangles, so what is
//! drawn and what reacts to a click cannot drift apart. All coordinates are
//! client coordinates, with the strip at the top of the client area.

use mmpolicy::theme;

use crate::canvas::Canvas;
use crate::color::Rgba;
use crate::font::AaFont;
use crate::geometry::{Pixels, Point, Rect, Size};
use crate::shape::{Arc, Corner, ONE, area, q8};
use crate::text::{BODY_PX, CAPTION_PX};

/// Height of the band the tabs stand on.
pub const STRIP_H: i32 = 40;
/// Height of the row under the tabs, in the active tab's colour.
pub const TOOLBAR_H: i32 = 30;
/// Strip plus toolbar: where the content panel starts.
pub const CHROME_H: i32 = STRIP_H + TOOLBAR_H;
/// Toolbar-coloured margin at the left, right and bottom of the content panel.
pub const CONTENT_MARGIN: i32 = 4;
/// Corner radius of the content panel.
pub const CONTENT_RADIUS: i32 = 8;

/// Most tabs on the strip.
pub const MAX_TABS: usize = 8;
/// Most rows in the menu.
pub const MAX_ROWS: usize = 16;

/// Left inset of the first tab: room for the active tab's left flare.
const TABS_LEFT: i32 = 10;
/// Space above a tab.
const TAB_TOP: i32 = 4;
/// Width of a tab while every tab fits.
pub const TAB_MAX_W: i32 = 240;
/// Narrowest tab: icon and close button, no title.
pub const TAB_MIN_W: i32 = 66;
/// Radius of the top corners and of the base flares.
const TAB_RADIUS: i32 = 8;
/// Row through the middle of icons, titles, close marks and the plus. It is
/// centred on the band, not on the tab, because the tab continues downwards.
const MIDDLE: i32 = 21;

const ICON: i32 = 16;
const ICON_INSET: i32 = 11;
const TITLE_GAP: i32 = 9;
const CLOSE: i32 = 20;
const CLOSE_INSET: i32 = 8;
/// Odd, so the one-pixel strokes of the plus have a centre pixel.
const PLUS: i32 = 29;
const PLUS_GAP: i32 = 8;
const PLUS_ARM: i32 = 7;
const SEPARATOR_H: i32 = 18;

const MENU_W: i32 = 240;
const MENU_ROW_H: i32 = 32;
const MENU_PAD: i32 = 6;

const BAND: Rgba = Rgba::from_rgb(theme::TAB_STRIP);
const ACTIVE: Rgba = Rgba::from_rgb(theme::TAB_ACTIVE);
const HOVER: Rgba = Rgba::from_rgb(theme::TAB_HOVER);
const LINE: Rgba = Rgba::from_rgb(theme::TAB_SEPARATOR);
const MENU: Rgba = Rgba::from_rgb(theme::PANEL_RAISED);
const TEXT: Rgba = Rgba::from_rgb(theme::TEXT);
const MUTED: Rgba = Rgba::from_rgb(theme::TEXT_MUTED);

/// What a point on the strip belongs to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    Tab(usize),
    Close(usize),
    Plus,
}

/// The rectangles of one open tab.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TabSlot {
    pub frame: Rect<Pixels>,
    pub icon: Rect<Pixels>,
    /// Where the title may draw; zero wide when the tab is too narrow.
    pub title: Rect<Pixels>,
    pub close: Rect<Pixels>,
}

/// Geometry of the strip for a list of tabs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Layout {
    slots: [TabSlot; MAX_TABS],
    count: usize,
    pub plus: Rect<Pixels>,
}

impl Layout {
    /// Lay `count` tabs (at most [`MAX_TABS`]) out left to right in a client
    /// `width` pixels wide. They share one width, [`TAB_MAX_W`] until they
    /// stop fitting.
    pub fn new(width: i32, count: usize) -> Self {
        let count = count.min(MAX_TABS);
        let room = width - TABS_LEFT - PLUS_GAP - PLUS - PLUS_GAP;
        let tab_w = (room / (count as i32).max(1)).clamp(TAB_MIN_W, TAB_MAX_W);
        let left = |index: usize| TABS_LEFT + index as i32 * tab_w;
        Layout {
            slots: core::array::from_fn(|index| TabSlot::new(left(index), tab_w)),
            count,
            plus: area(left(count) + PLUS_GAP, MIDDLE - PLUS / 2, PLUS, PLUS),
        }
    }

    /// The tabs' rectangles, left to right.
    pub fn tabs(&self) -> &[TabSlot] {
        &self.slots[..self.count]
    }

    /// What is at `(x, y)`. Tabs and the plus answer over the band's whole
    /// height, so the screen's top edge is a target; a close button answers
    /// only inside its own square.
    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        if !(0..STRIP_H).contains(&y) {
            return None;
        }
        let spans = |frame: Rect<Pixels>| frame.contains(Pixels(x), frame.origin.y);
        for (index, slot) in self.tabs().iter().enumerate() {
            if spans(slot.frame) {
                return Some(if slot.close.contains(Pixels(x), Pixels(y)) {
                    Hit::Close(index)
                } else {
                    Hit::Tab(index)
                });
            }
        }
        spans(self.plus).then_some(Hit::Plus)
    }
}

impl TabSlot {
    fn new(x: i32, width: i32) -> Self {
        let close_x = x + width - CLOSE_INSET - CLOSE;
        let title_x = x + ICON_INSET + ICON + TITLE_GAP;
        TabSlot {
            frame: area(x, TAB_TOP, width, STRIP_H - TAB_TOP),
            icon: area(x + ICON_INSET, MIDDLE - ICON / 2, ICON, ICON),
            title: area(
                title_x,
                TAB_TOP,
                (close_x - 4 - title_x).max(0),
                STRIP_H - TAB_TOP,
            ),
            close: area(close_x, MIDDLE - CLOSE / 2, CLOSE, CLOSE),
        }
    }
}

/// The row under the strip.
pub fn toolbar(client: Size<Pixels>) -> Rect<Pixels> {
    area(0, STRIP_H, client.width.0, TOOLBAR_H)
}

/// The panel the active tab's application paints in.
pub fn content(client: Size<Pixels>) -> Rect<Pixels> {
    area(
        CONTENT_MARGIN,
        CHROME_H,
        (client.width.0 - 2 * CONTENT_MARGIN).max(0),
        (client.height.0 - CHROME_H - CONTENT_MARGIN).max(0),
    )
}

/// Icons for tabs and menu rows, drawn as strokes in a 16 px square.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TabIcon {
    Chip,
    Chat,
    Document,
    Terminal,
    /// Any other program.
    Program,
}

/// What a tab shows.
#[derive(Clone, Copy, Debug)]
pub struct Tab<'a> {
    pub title: &'a str,
    pub icon: TabIcon,
}

/// Paint the whole band. It refills its own background, so it can be repainted
/// alone (a hover) without touching the toolbar or the content. `tabs` are the
/// ones `layout` was made for; without an `active` one they are all flat.
pub fn paint(
    canvas: &mut Canvas<'_>,
    layout: &Layout,
    tabs: &[Tab<'_>],
    active: Option<usize>,
    hover: Option<Hit>,
    menu_open: bool,
) {
    let width = canvas.size().width.0;
    canvas.fill_rect(area(0, 0, width, STRIP_H), BAND);

    let hovered = |index| matches!(hover, Some(Hit::Tab(i) | Hit::Close(i)) if i == index);
    let flat = |index| Some(index) != active && !hovered(index);
    let mut previous: Option<usize> = None;
    for (index, (slot, tab)) in layout.tabs().iter().zip(tabs).enumerate() {
        // A separator stands only between two tabs that have no shape.
        if previous.is_some_and(flat) && flat(index) {
            separator(canvas, slot.frame.origin.x.0);
        }
        previous = Some(index);
        if Some(index) != active {
            let ground = if hovered(index) {
                let frame = slot.frame;
                let pill = area(
                    frame.origin.x.0 + 2,
                    frame.origin.y.0 + 2,
                    frame.size.width.0 - 4,
                    frame.size.height.0 - 6,
                );
                canvas.fill_rounded(pill, TAB_RADIUS - 2, TAB_RADIUS - 2, HOVER);
                HOVER
            } else {
                BAND
            };
            let close_hovered = hover == Some(Hit::Close(index));
            paint_tab(canvas, slot, tab, MUTED, ground, close_hovered);
        }
    }
    if previous.is_some_and(flat) {
        separator(canvas, layout.plus.origin.x.0 - PLUS_GAP);
    }
    // Last, because its flares reach over the neighbouring tabs.
    if let Some(active) = active
        && let (Some(slot), Some(tab)) = (layout.tabs().get(active), tabs.get(active))
    {
        let (x, right) = (slot.frame.origin.x.0, slot.frame.right().0);
        canvas.fill_rounded(slot.frame, TAB_RADIUS, 0, ACTIVE);
        let flare_y = STRIP_H - TAB_RADIUS;
        // The flare curves around a circle beside the tab, so the block's own
        // far-top corner is the hollow one.
        canvas.corner(
            x - TAB_RADIUS,
            flare_y,
            TAB_RADIUS,
            Corner::BottomRight,
            Arc::Outside,
            ACTIVE,
        );
        canvas.corner(
            right,
            flare_y,
            TAB_RADIUS,
            Corner::BottomLeft,
            Arc::Outside,
            ACTIVE,
        );
        let close_hovered = hover == Some(Hit::Close(active));
        paint_tab(canvas, slot, tab, TEXT, ACTIVE, close_hovered);
    }

    let plus_ink = if menu_open || hover == Some(Hit::Plus) {
        canvas.fill_rounded(layout.plus, 6, 6, if menu_open { ACTIVE } else { HOVER });
        TEXT
    } else {
        MUTED
    };
    let (x, y) = middle(layout.plus);
    canvas.fill_rect(area(x - PLUS_ARM, y, 2 * PLUS_ARM + 1, 1), plus_ink);
    canvas.fill_rect(area(x, y - PLUS_ARM, 1, PLUS_ARM), plus_ink);
    canvas.fill_rect(area(x, y + 1, 1, PLUS_ARM), plus_ink);
}

fn separator(canvas: &mut Canvas<'_>, x: i32) {
    canvas.fill_rect(area(x, MIDDLE - SEPARATOR_H / 2, 1, SEPARATOR_H), LINE);
}

/// The pixel in the middle of a rectangle (the later one when it is even).
fn middle(frame: Rect<Pixels>) -> (i32, i32) {
    (
        frame.origin.x.0 + frame.size.width.0 / 2,
        frame.origin.y.0 + frame.size.height.0 / 2,
    )
}

fn paint_tab(
    canvas: &mut Canvas<'_>,
    slot: &TabSlot,
    tab: &Tab<'_>,
    ink: Rgba,
    ground: Rgba,
    close_hovered: bool,
) {
    paint_icon(canvas, slot.icon.origin, tab.icon, ink);
    title(canvas, slot.title, tab.title, ink, ground);
    let close = slot.close;
    let ink = if close_hovered {
        let lit = Rgba::from_rgb(theme::hover(ground.to_rgb()));
        canvas.fill_rounded(close, 5, 5, lit);
        TEXT
    } else {
        ink
    };
    let (x, y) = middle(close);
    let arm = q8(4) + ONE / 4;
    let (x, y) = (q8(x), q8(y));
    let stroke = ONE + ONE / 8;
    canvas.stroke_line((x - arm, y - arm), (x + arm, y + arm), stroke, ink);
    canvas.stroke_line((x - arm, y + arm), (x + arm, y - arm), stroke, ink);
}

/// Top of the line box that centres capital letters on row `middle`.
fn text_top(px: u8, middle: i32) -> i32 {
    // DejaVu capitals are 0.73 em tall.
    let capital = i32::from(px) * 73 / 100;
    let ascent = AaFont::embedded().map_or(0, |font| font.ascent(px));
    middle + (capital + 1) / 2 - ascent
}

/// Draw `text` with its capitals centred on row `middle`; returns the advance.
fn label(
    canvas: &mut Canvas<'_>,
    x: i32,
    middle: i32,
    text: &str,
    ink: Rgba,
    ground: Rgba,
    px: u8,
) -> i32 {
    let origin = Point {
        x: Pixels(x),
        y: Pixels(text_top(px, middle)),
    };
    canvas.draw_text_sized(origin, text, ink, ground, px) as i32
}

const ELLIPSIS: &str = "…";

/// The longest prefix of `text` that fits `room` pixels, and whether an
/// ellipsis (already accounted for) must follow it.
fn fit<'t>(font: &AaFont, text: &'t str, room: i32, px: u8) -> (&'t str, bool) {
    if font.measure(text, px) <= room {
        return (text, false);
    }
    let room = room - font.measure(ELLIPSIS, px);
    if room < 0 {
        return ("", false);
    }
    let mut used = 0;
    for (at, letter) in text.char_indices() {
        used += font.advance(letter, px);
        if used > room {
            return (text[..at].trim_end(), true);
        }
    }
    (text, true)
}

fn title(canvas: &mut Canvas<'_>, room: Rect<Pixels>, text: &str, ink: Rgba, ground: Rgba) {
    let Some(font) = AaFont::embedded() else {
        return;
    };
    let (shown, clipped) = fit(&font, text, room.size.width.0, BODY_PX);
    let x = room.origin.x.0;
    let end = x + label(canvas, x, MIDDLE, shown, ink, ground, BODY_PX);
    if clipped {
        label(canvas, end, MIDDLE, ELLIPSIS, ink, ground, BODY_PX);
    }
}

/// Paint the toolbar row: a caption and its value at the left, a hint at the
/// right. It has the active tab's colour and no line above it.
pub fn paint_toolbar(canvas: &mut Canvas<'_>, caption: &str, value: &str, hint: &str) {
    let row = toolbar(canvas.size());
    canvas.fill_rect(row, ACTIVE);
    let (_, y) = middle(row);
    let x = TABS_LEFT + ICON_INSET;
    let end = x + label(canvas, x, y, caption, MUTED, ACTIVE, CAPTION_PX);
    label(canvas, end, y, value, TEXT, ACTIVE, CAPTION_PX);
    let hint_w = canvas.measure_text_sized(hint, CAPTION_PX) as i32;
    let hint_x = row.right().0 - x - hint_w;
    label(canvas, hint_x, y, hint, MUTED, ACTIVE, CAPTION_PX);
}

/// Frame the content panel once its application has painted it: the margin
/// around it and its rounded corners, in the toolbar's colour.
pub fn frame_content(canvas: &mut Canvas<'_>) {
    let size = canvas.size();
    let panel = content(size);
    let height = size.height.0 - CHROME_H;
    canvas.fill_rect(area(0, CHROME_H, CONTENT_MARGIN, height), ACTIVE);
    canvas.fill_rect(
        area(panel.right().0, CHROME_H, CONTENT_MARGIN, height),
        ACTIVE,
    );
    canvas.fill_rect(
        area(0, panel.bottom().0, size.width.0, CONTENT_MARGIN),
        ACTIVE,
    );
    canvas.round_off(panel, CONTENT_RADIUS, ACTIVE);
}

/// Round the corners of a program's own surface, which covers exactly
/// [`content`], like [`frame_content`] rounds the panel under it.
pub fn round_client(canvas: &mut Canvas<'_>) {
    let size = canvas.size();
    canvas.round_off(
        area(0, 0, size.width.0, size.height.0),
        CONTENT_RADIUS,
        ACTIVE,
    );
}

/// Geometry of the menu the plus opens: one row per program.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Menu {
    pub frame: Rect<Pixels>,
    slots: [Rect<Pixels>; MAX_ROWS],
    count: usize,
}

impl Menu {
    /// Hang a menu of `count` rows (at most [`MAX_ROWS`]) under the plus, moved
    /// left when it would leave a client `width` pixels wide. An empty menu
    /// keeps the room of one row, for [`paint_menu_note`].
    pub fn new(width: i32, layout: &Layout, count: usize) -> Self {
        let x = layout
            .plus
            .origin
            .x
            .0
            .min(width - MENU_W - 2 * CONTENT_MARGIN)
            .max(0);
        Self::at(x, STRIP_H + 2, count.min(MAX_ROWS))
    }

    /// The same menu in the coordinates of a surface that is only the menu.
    pub fn on_own_surface(&self) -> Self {
        Self::at(0, 0, self.count)
    }

    fn at(x: i32, y: i32, count: usize) -> Self {
        let height = 2 * MENU_PAD + count.max(1) as i32 * MENU_ROW_H;
        Menu {
            frame: area(x, y, MENU_W, height),
            slots: core::array::from_fn(|row| {
                area(
                    x + MENU_PAD,
                    y + MENU_PAD + row as i32 * MENU_ROW_H,
                    MENU_W - 2 * MENU_PAD,
                    MENU_ROW_H,
                )
            }),
            count,
        }
    }

    /// The rows' rectangles, top to bottom.
    pub fn rows(&self) -> &[Rect<Pixels>] {
        &self.slots[..self.count]
    }

    pub fn row_at(&self, x: i32, y: i32) -> Option<usize> {
        self.rows()
            .iter()
            .position(|row| row.contains(Pixels(x), Pixels(y)))
    }
}

/// Paint the menu's panel. Its soft corners blend with what is below, so this
/// belongs to a full repaint only; [`paint_menu_rows`] is repeatable.
pub fn paint_menu_panel(canvas: &mut Canvas<'_>, menu: &Menu) {
    canvas.fill_rounded(menu.frame, 8, 8, MENU);
    canvas.stroke_rounded(menu.frame, 8, LINE);
}

/// Paint [`Menu::on_own_surface`] on its surface, which has no transparency:
/// its corners show the toolbar above and the content's colour below.
pub fn paint_menu_surface(canvas: &mut Canvas<'_>, menu: &Menu) {
    let size = canvas.size();
    let toolbar_h = CHROME_H - (STRIP_H + 2);
    canvas.clear(Rgba::from_rgb(theme::SURFACE_SUNKEN));
    canvas.fill_rect(area(0, 0, size.width.0, toolbar_h), ACTIVE);
    paint_menu_panel(canvas, menu);
}

/// What a menu row shows: a program, and its state at the right.
#[derive(Clone, Copy, Debug)]
pub struct MenuEntry<'a> {
    pub tab: Tab<'a>,
    pub state: &'a str,
}

/// Paint the menu's rows over an already painted panel.
pub fn paint_menu_rows(
    canvas: &mut Canvas<'_>,
    menu: &Menu,
    entries: &[MenuEntry<'_>],
    selected: usize,
) {
    for (index, (row, entry)) in menu.rows().iter().zip(entries).enumerate() {
        canvas.fill_rect(*row, MENU);
        let (ground, ink) = if index == selected {
            canvas.fill_rounded(*row, 5, 5, ACTIVE);
            (ACTIVE, TEXT)
        } else {
            (MENU, MUTED)
        };
        let (_, y) = middle(*row);
        let x = row.origin.x.0 + ICON_INSET;
        let at = Point {
            x: Pixels(x),
            y: Pixels(y - ICON / 2),
        };
        paint_icon(canvas, at, entry.tab.icon, ink);
        let title_x = x + ICON + TITLE_GAP;
        label(canvas, title_x, y, entry.tab.title, ink, ground, BODY_PX);
        let state_w = canvas.measure_text_sized(entry.state, CAPTION_PX) as i32;
        let state_x = row.right().0 - ICON_INSET - state_w;
        label(canvas, state_x, y, entry.state, MUTED, ground, CAPTION_PX);
    }
}

/// Paint `text` where an empty menu would have its first row.
pub fn paint_menu_note(canvas: &mut Canvas<'_>, menu: &Menu, text: &str) {
    let (_, y) = middle(menu.slots[0]);
    let x = menu.slots[0].origin.x.0 + ICON_INSET;
    label(canvas, x, y, text, MUTED, MENU, BODY_PX);
}

/// Paint a 16×16 stroked icon whose top-left is `at`.
pub fn paint_icon(canvas: &mut Canvas<'_>, at: Point<Pixels>, icon: TabIcon, ink: Rgba) {
    let (x, y) = (at.x.0, at.y.0);
    // Half pixels, so strokes can run through pixel centres.
    let half = |column: i32, row: i32| (q8(x) + column * (ONE / 2), q8(y) + row * (ONE / 2));
    match icon {
        TabIcon::Chip => {
            canvas.stroke_rounded(area(x + 3, y + 3, 10, 10), 2, ink);
            canvas.stroke_rounded(area(x + 6, y + 6, 4, 4), 1, ink);
            for pin in [5, 10] {
                canvas.fill_rect(area(x + pin, y + 1, 1, 2), ink);
                canvas.fill_rect(area(x + pin, y + 13, 1, 2), ink);
                canvas.fill_rect(area(x + 1, y + pin, 2, 1), ink);
                canvas.fill_rect(area(x + 13, y + pin, 2, 1), ink);
            }
        }
        TabIcon::Chat => {
            canvas.stroke_rounded(area(x + 1, y + 1, 14, 11), 3, ink);
            canvas.stroke_line(half(9, 24), half(9, 29), ONE, ink);
            canvas.stroke_line(half(9, 29), half(14, 24), ONE, ink);
            for dot in [10, 16, 22] {
                canvas.stroke_line(half(dot, 13), half(dot, 13), ONE + ONE / 2, ink);
            }
        }
        TabIcon::Document => {
            canvas.stroke_rounded(area(x + 2, y + 1, 12, 14), 2, ink);
            canvas.fill_rect(area(x + 5, y + 5, 6, 1), ink);
            canvas.fill_rect(area(x + 5, y + 8, 6, 1), ink);
            canvas.fill_rect(area(x + 5, y + 11, 3, 1), ink);
        }
        TabIcon::Terminal => {
            canvas.stroke_rounded(area(x + 1, y + 2, 14, 12), 2, ink);
            canvas.stroke_line(half(8, 11), half(13, 16), ONE + ONE / 8, ink);
            canvas.stroke_line(half(13, 16), half(8, 21), ONE + ONE / 8, ink);
            canvas.fill_rect(area(x + 8, y + 10, 4, 1), ink);
        }
        TabIcon::Program => {
            canvas.stroke_rounded(area(x + 1, y + 2, 14, 12), 2, ink);
            canvas.fill_rect(area(x + 2, y + 5, 12, 1), ink);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABS: [Tab<'static>; 4] = [
        Tab {
            title: "Drivers",
            icon: TabIcon::Chip,
        },
        Tab {
            title: "Chat",
            icon: TabIcon::Chat,
        },
        Tab {
            title: "Editor",
            icon: TabIcon::Document,
        },
        Tab {
            title: "Terminal",
            icon: TabIcon::Terminal,
        },
    ];

    fn render(width: i32, height: i32, f: impl FnOnce(&mut Canvas<'_>)) -> Vec<u32> {
        let mut pixels = vec![0xDEAD00; (width * height) as usize];
        f(&mut Canvas::new(
            &mut pixels,
            area(0, 0, width, height).size,
        ));
        pixels
    }

    fn strip(width: i32, active: Option<usize>, hover: Option<Hit>) -> Vec<u32> {
        let layout = Layout::new(width, TABS.len());
        render(width, STRIP_H, |canvas| {
            paint(canvas, &layout, &TABS, active, hover, false);
        })
    }

    #[test]
    fn tabs_have_one_constant_width_and_the_plus_follows_the_last() {
        let layout = Layout::new(1276, 4);
        let frames: Vec<_> = layout.tabs().iter().map(|slot| slot.frame).collect();
        assert_eq!(
            frames,
            [10, 250, 490, 730].map(|x| area(x, 4, 240, 36)).to_vec()
        );
        assert_eq!(layout.plus, area(978, 7, 29, 29));
    }

    #[test]
    fn tabs_shrink_together_when_they_do_not_fit() {
        let layout = Layout::new(860, 4);
        let widths: Vec<_> = layout
            .tabs()
            .iter()
            .map(|slot| slot.frame.size.width.0)
            .collect();
        assert_eq!(widths, [201; 4]);
        assert!(layout.plus.right().0 <= 860);
    }

    /// Closing a tab is one tab less: the others move together.
    #[test]
    fn fewer_tabs_leave_no_gap() {
        let layout = Layout::new(1276, 3);
        assert_eq!(layout.tabs().len(), 3);
        assert_eq!(layout.tabs()[1].frame, area(250, 4, 240, 36));
        assert_eq!(layout.tabs()[2].frame, area(490, 4, 240, 36));
        assert_eq!(layout.plus.origin.x.0, 738);
        assert_eq!(layout.hit(300, 20), Some(Hit::Tab(1)));
        assert_eq!(layout.hit(800, 20), None);
    }

    #[test]
    fn without_tabs_only_the_plus_is_there() {
        let layout = Layout::new(1276, 0);
        assert!(layout.tabs().is_empty());
        assert_eq!(layout.plus, area(18, 7, 29, 29));
        assert_eq!(layout.hit(30, 20), Some(Hit::Plus));
        assert_eq!(layout.hit(10, 20), None);
        let pixels = render(1276, STRIP_H, |canvas| {
            paint(canvas, &layout, &[], None, None, false);
        });
        for (at, pixel) in pixels.iter().enumerate() {
            let x = at as i32 % 1276;
            if !(18..18 + PLUS).contains(&x) {
                assert_eq!(*pixel, theme::TAB_STRIP);
            }
        }
    }

    /// Closing the last tab shows the home screen, so that one closes too.
    #[test]
    fn every_tab_has_a_close_button() {
        for count in 1..=MAX_TABS {
            let layout = Layout::new(1276, count);
            for (index, slot) in layout.tabs().iter().enumerate() {
                let (x, y) = middle(slot.close);
                assert_eq!(layout.hit(x, y), Some(Hit::Close(index)));
            }
        }
    }

    #[test]
    fn more_tabs_or_rows_than_fit_are_left_out() {
        let layout = Layout::new(1276, MAX_TABS + 1);
        assert_eq!(layout, Layout::new(1276, MAX_TABS));
        assert_eq!(Menu::new(1276, &layout, 99).rows().len(), MAX_ROWS);
    }

    /// Nothing overlaps or leaves the client at any usable width. The desktop
    /// needs 864 pixels; the narrowest that holds every tab is 583.
    #[test]
    fn every_width_and_count_is_well_formed() {
        for width in 583..=1280 {
            for count in 0..=MAX_TABS {
                let layout = Layout::new(width, count);
                let mut edge = TAB_RADIUS;
                for slot in layout.tabs() {
                    assert!(slot.frame.origin.x.0 >= edge);
                    edge = slot.frame.right().0;
                    assert!(slot.icon.right() <= slot.title.origin.x);
                    assert!(slot.title.right() <= slot.close.origin.x);
                    assert!(slot.close.right() < slot.frame.right());
                }
                assert!(layout.plus.origin.x.0 >= edge + TAB_RADIUS);
                assert!(layout.plus.right().0 <= width, "{width} {count}");
                let menu = Menu::new(width, &layout, 3);
                assert!(menu.frame.origin.x.0 >= 0 && menu.frame.right().0 <= width);
            }
        }
    }

    #[test]
    fn hits_tell_the_tab_from_its_close_button_and_the_plus() {
        let layout = Layout::new(1276, 4);
        for (index, slot) in layout.tabs().iter().enumerate() {
            let (left, right) = (slot.frame.origin.x.0, slot.frame.right().0);
            assert_eq!(layout.hit(left, 20), Some(Hit::Tab(index)));
            assert_eq!(layout.hit(right - 1, 20), Some(Hit::Tab(index)));
            // The screen's top edge and the row above the toolbar both count.
            assert_eq!(layout.hit(left + 60, 0), Some(Hit::Tab(index)));
            assert_eq!(layout.hit(left + 60, STRIP_H - 1), Some(Hit::Tab(index)));

            let close = slot.close;
            let (x0, y0) = (close.origin.x.0, close.origin.y.0);
            let (x1, y1) = (close.right().0 - 1, close.bottom().0 - 1);
            for (x, y) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)] {
                assert_eq!(layout.hit(x, y), Some(Hit::Close(index)));
            }
            for (x, y) in [(x0 - 1, y0), (x1 + 1, y0), (x0, y0 - 1), (x0, y1 + 1)] {
                assert_eq!(layout.hit(x, y), Some(Hit::Tab(index)));
            }
        }
        let plus = layout.plus;
        assert_eq!(layout.hit(plus.origin.x.0, 20), Some(Hit::Plus));
        assert_eq!(layout.hit(plus.right().0 - 1, 0), Some(Hit::Plus));
        for (x, y) in [
            (0, 20),
            (plus.origin.x.0 - 1, 20),
            (plus.right().0, 20),
            (300, -1),
            (300, STRIP_H),
        ] {
            assert_eq!(layout.hit(x, y), None, "{x},{y}");
        }
    }

    #[test]
    fn menu_rows_answer_in_order_and_the_padding_does_not() {
        let layout = Layout::new(860, 4);
        let menu = Menu::new(860, &layout, 4);
        for (index, row) in menu.rows().iter().enumerate() {
            let (x, y) = middle(*row);
            assert_eq!(menu.row_at(x, y), Some(index));
        }
        assert_eq!(
            menu.row_at(menu.frame.origin.x.0, menu.frame.origin.y.0),
            None
        );
        assert!(
            menu.frame.origin.y.0 >= STRIP_H,
            "a hover repaint of the strip would cut it"
        );
        assert!(menu.frame.bottom() > menu.rows()[3].bottom());
    }

    /// The menu is a surface of its own: same shape, from its own corner.
    #[test]
    fn the_menu_on_its_own_surface_keeps_its_shape() {
        let layout = Layout::new(860, 2);
        for count in [0, 1, MAX_ROWS] {
            let menu = Menu::new(860, &layout, count);
            let own = menu.on_own_surface();
            assert_eq!(own.frame.size, menu.frame.size);
            assert_eq!((own.frame.origin.x.0, own.frame.origin.y.0), (0, 0));
            for (row, moved) in menu.rows().iter().zip(own.rows()) {
                assert_eq!(moved.origin + menu.frame.origin, row.origin);
                assert_eq!(moved.size, row.size);
            }
            // The kernel allows 128 pages for it, and no window under 34 rows.
            let (w, h) = (own.frame.size.width.0, own.frame.size.height.0);
            assert!(w * h * 4 <= 128 * 4096 && h >= 34);
        }
    }

    /// The active tab's base is exactly the toolbar's colour across its whole
    /// width, with a flare on each side; there is no line in between.
    #[test]
    fn the_active_tab_merges_with_the_toolbar() {
        for active in 0..4 {
            let layout = Layout::new(1276, 4);
            let pixels = render(1276, CHROME_H, |canvas| {
                paint(canvas, &layout, &TABS, Some(active), None, false);
                paint_toolbar(canvas, "a", "1", "b");
            });
            let at = |x: i32, y: i32| pixels[(y * 1276 + x) as usize];
            let frame = layout.tabs()[active].frame;
            let (left, right) = (frame.origin.x.0, frame.right().0);
            for x in left..right {
                assert_eq!(at(x, STRIP_H - 1), theme::TAB_ACTIVE);
                assert_eq!(at(x, STRIP_H), theme::TAB_ACTIVE);
            }
            // Flares: nearly solid beside the tab, gone 8 px out and 8 px up.
            for x in [left - 1, right] {
                assert_eq!(at(x, STRIP_H - 1), theme::TAB_ACTIVE);
                assert_eq!(at(x, STRIP_H - TAB_RADIUS - 1), theme::TAB_STRIP);
            }
            assert_eq!(
                at(left - TAB_RADIUS, STRIP_H - TAB_RADIUS),
                theme::TAB_STRIP
            );
            assert_eq!(
                at(right + TAB_RADIUS - 1, STRIP_H - TAB_RADIUS),
                theme::TAB_STRIP
            );
            // Rounded top corners show the band.
            assert_eq!(at(left, TAB_TOP), theme::TAB_STRIP);
            assert_eq!(at(right - 1, TAB_TOP), theme::TAB_STRIP);
            assert_eq!(at(left + TAB_RADIUS, TAB_TOP), theme::TAB_ACTIVE);
        }
    }

    /// The strip is repainted alone on a hover, so painting it again over
    /// itself must give the same pixels (no blend may pile up).
    #[test]
    fn repainting_is_idempotent() {
        let layout = Layout::new(860, 4);
        let menu = Menu::new(860, &layout, 4);
        let entries = TABS.map(|tab| MenuEntry { tab, state: "open" });
        let scene = |canvas: &mut Canvas<'_>| {
            paint(canvas, &layout, &TABS, Some(1), Some(Hit::Close(2)), true);
            paint_menu_rows(canvas, &menu, &entries, 2);
        };
        let once = render(860, 240, |canvas| {
            paint_menu_panel(canvas, &menu);
            scene(canvas);
        });
        let twice = render(860, 240, |canvas| {
            paint_menu_panel(canvas, &menu);
            scene(canvas);
            scene(canvas);
        });
        assert!(once == twice);
    }

    #[test]
    fn each_hover_target_looks_different() {
        let hovers = [
            None,
            Some(Hit::Tab(0)),
            Some(Hit::Close(0)),
            Some(Hit::Tab(1)),
            Some(Hit::Close(1)),
            Some(Hit::Plus),
        ];
        let frames: Vec<_> = hovers
            .iter()
            .map(|hover| strip(1276, Some(1), *hover))
            .collect();
        for (first, frame) in frames.iter().enumerate() {
            for (second, other) in frames.iter().enumerate().skip(first + 1) {
                // The active tab itself has no hover shape, only its x has.
                let same_by_design = (first, second) == (0, 3);
                assert_eq!(frame == other, same_by_design, "{first} vs {second}");
            }
        }
    }

    #[test]
    fn titles_are_measured_with_the_font_and_clipped_with_an_ellipsis() {
        let font = AaFont::embedded().expect("embedded font");
        assert_eq!(fit(&font, "Terminal", 200, BODY_PX), ("Terminal", false));
        let exact = font.measure("Terminal", BODY_PX);
        assert_eq!(fit(&font, "Terminal", exact, BODY_PX), ("Terminal", false));
        for room in 0..exact {
            let (shown, clipped) = fit(&font, "Terminal", room, BODY_PX);
            let mark = if clipped {
                font.measure(ELLIPSIS, BODY_PX)
            } else {
                0
            };
            assert!(shown.len() < "Terminal".len());
            assert!(font.measure(shown, BODY_PX) + mark <= room);
        }
        // The subset really has the ellipsis; a missing glyph would draw `?`.
        let glyph = |letter| {
            let mut font = AaFont::embedded().expect("embedded font");
            font.rasterize(letter, BODY_PX).expect("glyph").coverage
        };
        assert!(glyph('…') != glyph('?'));
    }

    #[test]
    fn icons_stay_in_their_square_and_differ() {
        let icons = [
            TabIcon::Chip,
            TabIcon::Chat,
            TabIcon::Document,
            TabIcon::Terminal,
            TabIcon::Program,
        ];
        let drawn: Vec<_> = icons
            .iter()
            .map(|icon| {
                let mut pixels = vec![0u32; 32 * 32];
                let mut canvas = Canvas::new(&mut pixels, area(0, 0, 32, 32).size);
                paint_icon(&mut canvas, area(8, 8, 0, 0).origin, *icon, TEXT);
                for y in 0..32 {
                    for x in 0..32 {
                        if !(8..24).contains(&x) || !(8..24).contains(&y) {
                            assert_eq!(pixels[y * 32 + x], 0, "{icon:?} at {x},{y}");
                        }
                    }
                }
                pixels
            })
            .collect();
        for first in 0..drawn.len() {
            for second in first + 1..drawn.len() {
                assert!(drawn[first] != drawn[second]);
            }
        }
    }

    #[test]
    fn the_content_panel_is_framed_and_rounded() {
        let pixels = render(400, 300, |canvas| {
            canvas.fill_rect(
                content(canvas.size()),
                Rgba::from_rgb(theme::SURFACE_SUNKEN),
            );
            frame_content(canvas);
        });
        let at = |x: i32, y: i32| pixels[(y * 400 + x) as usize];
        for (x, y) in [
            (0, CHROME_H),
            (399, 200),
            (200, 299),
            (3, 150),
            (4, CHROME_H),
            (395, 295),
        ] {
            assert_eq!(at(x, y), theme::TAB_ACTIVE, "{x},{y}");
        }
        for (x, y) in [(200, CHROME_H), (4, 150), (395, 150), (200, 295)] {
            assert_eq!(at(x, y), theme::SURFACE_SUNKEN, "{x},{y}");
        }
    }
    /// A program's surface covers the panel exactly, with the same corners.
    #[test]
    fn a_programs_surface_is_rounded_like_the_panel() {
        let sunken = Rgba::from_rgb(theme::SURFACE_SUNKEN);
        let panel = content(area(0, 0, 400, 300).size);
        let (w, h) = (panel.size.width.0, panel.size.height.0);
        let shell = render(400, 300, |canvas| {
            canvas.fill_rect(panel, sunken);
            frame_content(canvas);
        });
        let program = render(w, h, |canvas| {
            canvas.clear(sunken);
            round_client(canvas);
        });
        for y in 0..h {
            for x in 0..w {
                let under = (y + panel.origin.y.0) * 400 + x + panel.origin.x.0;
                assert_eq!(program[(y * w + x) as usize], shell[under as usize]);
            }
        }
    }
}
