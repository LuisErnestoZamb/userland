//! The browser-style tab strip: one pure layout, its painter and its hit test.
//!
//! The strip is a near-black band. The active tab is a lighter shape with
//! rounded top corners and concave flares at its base; it has the toolbar
//! row's colour and no line under it, so tab and toolbar read as one surface.
//! Inactive tabs are flat on the band. The `+` button sits right after the
//! last tab and opens a [`Menu`].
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
    /// Absent on the last open tab, which cannot be closed.
    pub close: Option<Rect<Pixels>>,
}

/// Geometry of the strip for `N` tabs, of which some may be closed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Layout<const N: usize> {
    /// By tab index; `None` for a closed tab.
    pub tabs: [Option<TabSlot>; N],
    pub plus: Rect<Pixels>,
}

impl<const N: usize> Layout<N> {
    /// Lay the open tabs out left to right in a client `width` pixels wide.
    /// They share one width, [`TAB_MAX_W`] until they stop fitting.
    pub fn new(width: i32, closed: &[bool; N]) -> Self {
        let open = closed.iter().filter(|is_closed| !**is_closed).count() as i32;
        let room = width - TABS_LEFT - PLUS_GAP - PLUS - PLUS_GAP;
        let tab_w = (room / open.max(1)).clamp(TAB_MIN_W, TAB_MAX_W);
        let mut x = TABS_LEFT;
        let tabs = core::array::from_fn(|index| {
            if closed[index] {
                return None;
            }
            let slot = TabSlot::new(x, tab_w, open > 1);
            x += tab_w;
            Some(slot)
        });
        Layout {
            tabs,
            plus: area(x + PLUS_GAP, MIDDLE - PLUS / 2, PLUS, PLUS),
        }
    }

    /// What is at `(x, y)`. Tabs and the plus answer over the band's whole
    /// height, so the screen's top edge is a target; a close button answers
    /// only inside its own square.
    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        if !(0..STRIP_H).contains(&y) {
            return None;
        }
        let spans = |frame: Rect<Pixels>| frame.contains(Pixels(x), frame.origin.y);
        for (index, slot) in self.tabs.iter().enumerate() {
            let Some(slot) = slot else { continue };
            if spans(slot.frame) {
                let on_close = slot
                    .close
                    .is_some_and(|close| close.contains(Pixels(x), Pixels(y)));
                return Some(if on_close {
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
    fn new(x: i32, width: i32, closable: bool) -> Self {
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
            close: closable.then(|| area(close_x, MIDDLE - CLOSE / 2, CLOSE, CLOSE)),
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
}

/// What a tab shows.
#[derive(Clone, Copy, Debug)]
pub struct Tab<'a> {
    pub title: &'a str,
    pub icon: TabIcon,
}

/// Paint the whole band. It refills its own background, so it can be repainted
/// alone (a hover) without touching the toolbar or the content.
pub fn paint<const N: usize>(
    canvas: &mut Canvas<'_>,
    layout: &Layout<N>,
    tabs: &[Tab<'_>; N],
    active: usize,
    hover: Option<Hit>,
    menu_open: bool,
) {
    let width = canvas.size().width.0;
    canvas.fill_rect(area(0, 0, width, STRIP_H), BAND);

    let hovered = |index| matches!(hover, Some(Hit::Tab(i) | Hit::Close(i)) if i == index);
    let flat = |index| index != active && !hovered(index);
    let mut previous: Option<usize> = None;
    for (index, slot) in layout.tabs.iter().enumerate() {
        let Some(slot) = slot else { continue };
        // A separator stands only between two tabs that have no shape.
        if previous.is_some_and(flat) && flat(index) {
            separator(canvas, slot.frame.origin.x.0);
        }
        previous = Some(index);
        if index != active {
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
            paint_tab(canvas, slot, &tabs[index], MUTED, ground, close_hovered);
        }
    }
    if previous.is_some_and(flat) {
        separator(canvas, layout.plus.origin.x.0 - PLUS_GAP);
    }
    // Last, because its flares reach over the neighbouring tabs.
    if let Some(Some(slot)) = layout.tabs.get(active) {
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
        paint_tab(canvas, slot, &tabs[active], TEXT, ACTIVE, close_hovered);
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
    let Some(close) = slot.close else { return };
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

/// Geometry of the menu the plus opens: one row per tab, open or closed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Menu<const N: usize> {
    pub frame: Rect<Pixels>,
    pub rows: [Rect<Pixels>; N],
}

impl<const N: usize> Menu<N> {
    /// Hang the menu under the plus, moved left when it would leave a client
    /// `width` pixels wide.
    pub fn new(width: i32, layout: &Layout<N>) -> Self {
        let x = layout
            .plus
            .origin
            .x
            .0
            .min(width - MENU_W - 2 * CONTENT_MARGIN)
            .max(0);
        let y = STRIP_H + 2;
        let height = 2 * MENU_PAD + N as i32 * MENU_ROW_H;
        Menu {
            frame: area(x, y, MENU_W, height),
            rows: core::array::from_fn(|row| {
                area(
                    x + MENU_PAD,
                    y + MENU_PAD + row as i32 * MENU_ROW_H,
                    MENU_W - 2 * MENU_PAD,
                    MENU_ROW_H,
                )
            }),
        }
    }

    pub fn row_at(&self, x: i32, y: i32) -> Option<usize> {
        self.rows
            .iter()
            .position(|row| row.contains(Pixels(x), Pixels(y)))
    }
}

/// Paint the menu's panel. Its soft corners blend with what is below, so this
/// belongs to a full repaint only; [`paint_menu_rows`] is repeatable.
pub fn paint_menu_panel<const N: usize>(canvas: &mut Canvas<'_>, menu: &Menu<N>) {
    canvas.fill_rounded(menu.frame, 8, 8, MENU);
    canvas.stroke_rounded(menu.frame, 8, LINE);
}

/// Paint the menu's rows over an already painted panel.
pub fn paint_menu_rows<const N: usize>(
    canvas: &mut Canvas<'_>,
    menu: &Menu<N>,
    tabs: &[Tab<'_>; N],
    closed: &[bool; N],
    selected: usize,
) {
    for (index, row) in menu.rows.iter().enumerate() {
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
        paint_icon(canvas, at, tabs[index].icon, ink);
        let title_x = x + ICON + TITLE_GAP;
        label(canvas, title_x, y, tabs[index].title, ink, ground, BODY_PX);
        let state = if closed[index] { "closed" } else { "open" };
        let state_w = canvas.measure_text_sized(state, CAPTION_PX) as i32;
        let state_x = row.right().0 - ICON_INSET - state_w;
        label(canvas, state_x, y, state, MUTED, ground, CAPTION_PX);
    }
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE_CLOSED: [bool; 4] = [false; 4];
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

    /// Every combination of closed tabs that leaves at least one open.
    fn closed_sets() -> impl Iterator<Item = [bool; 4]> {
        (0..15u32).map(|bits| core::array::from_fn(|tab| bits & (1 << tab) != 0))
    }

    fn render(width: i32, height: i32, f: impl FnOnce(&mut Canvas<'_>)) -> Vec<u32> {
        let mut pixels = vec![0xDEAD00; (width * height) as usize];
        f(&mut Canvas::new(
            &mut pixels,
            area(0, 0, width, height).size,
        ));
        pixels
    }

    fn strip(width: i32, closed: &[bool; 4], active: usize, hover: Option<Hit>) -> Vec<u32> {
        let layout = Layout::new(width, closed);
        render(width, STRIP_H, |canvas| {
            paint(canvas, &layout, &TABS, active, hover, false);
        })
    }

    #[test]
    fn tabs_have_one_constant_width_and_the_plus_follows_the_last() {
        let layout = Layout::new(1276, &NONE_CLOSED);
        let frames: Vec<_> = layout
            .tabs
            .iter()
            .flatten()
            .map(|slot| slot.frame)
            .collect();
        assert_eq!(
            frames,
            [10, 250, 490, 730].map(|x| area(x, 4, 240, 36)).to_vec()
        );
        assert_eq!(layout.plus, area(978, 7, 29, 29));
    }

    #[test]
    fn tabs_shrink_together_when_they_do_not_fit() {
        let layout = Layout::new(860, &NONE_CLOSED);
        let widths: Vec<_> = layout
            .tabs
            .iter()
            .flatten()
            .map(|slot| slot.frame.size.width.0)
            .collect();
        assert_eq!(widths, [201; 4]);
        assert!(layout.plus.right().0 <= 860);
    }

    #[test]
    fn a_closed_tab_leaves_no_gap_and_keeps_the_other_indices() {
        let layout = Layout::new(1276, &[false, true, false, false]);
        assert_eq!(layout.tabs[1], None);
        assert_eq!(layout.tabs[2].expect("open").frame, area(250, 4, 240, 36));
        assert_eq!(layout.tabs[3].expect("open").frame, area(490, 4, 240, 36));
        assert_eq!(layout.plus.origin.x.0, 738);
        assert_eq!(layout.hit(300, 20), Some(Hit::Tab(2)));
    }

    /// The desktop refuses to close its last tab, so that tab offers no x.
    #[test]
    fn the_last_open_tab_has_no_close_button() {
        for closed in closed_sets() {
            let open = closed.iter().filter(|closed| !**closed).count();
            for slot in Layout::new(1276, &closed).tabs.iter().flatten() {
                assert_eq!(slot.close.is_some(), open > 1);
            }
        }
    }

    /// Nothing overlaps or leaves the client at any usable width.
    #[test]
    fn every_width_and_closed_set_is_well_formed() {
        for width in 320..=1280 {
            for closed in closed_sets() {
                let layout = Layout::new(width, &closed);
                let mut edge = TAB_RADIUS;
                for slot in layout.tabs.iter().flatten() {
                    assert!(slot.frame.origin.x.0 >= edge);
                    edge = slot.frame.right().0;
                    assert!(slot.icon.right() <= slot.title.origin.x);
                    if let Some(close) = slot.close {
                        assert!(slot.title.right() <= close.origin.x);
                        assert!(close.right() < slot.frame.right());
                    }
                }
                assert!(layout.plus.origin.x.0 >= edge + TAB_RADIUS);
                assert!(layout.plus.right().0 <= width, "{width} {closed:?}");
                let menu = Menu::new(width, &layout);
                assert!(menu.frame.origin.x.0 >= 0 && menu.frame.right().0 <= width);
            }
        }
    }

    #[test]
    fn hits_tell_the_tab_from_its_close_button_and_the_plus() {
        let layout = Layout::new(1276, &NONE_CLOSED);
        for (index, slot) in layout.tabs.iter().enumerate() {
            let slot = slot.expect("open");
            let (left, right) = (slot.frame.origin.x.0, slot.frame.right().0);
            assert_eq!(layout.hit(left, 20), Some(Hit::Tab(index)));
            assert_eq!(layout.hit(right - 1, 20), Some(Hit::Tab(index)));
            // The screen's top edge and the row above the toolbar both count.
            assert_eq!(layout.hit(left + 60, 0), Some(Hit::Tab(index)));
            assert_eq!(layout.hit(left + 60, STRIP_H - 1), Some(Hit::Tab(index)));

            let close = slot.close.expect("closable");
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
        let layout = Layout::new(860, &NONE_CLOSED);
        let menu = Menu::new(860, &layout);
        for (index, row) in menu.rows.iter().enumerate() {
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
        assert!(menu.frame.bottom() > menu.rows[3].bottom());
    }

    /// The active tab's base is exactly the toolbar's colour across its whole
    /// width, with a flare on each side; there is no line in between.
    #[test]
    fn the_active_tab_merges_with_the_toolbar() {
        for active in 0..4 {
            let layout = Layout::new(1276, &NONE_CLOSED);
            let pixels = render(1276, CHROME_H, |canvas| {
                paint(canvas, &layout, &TABS, active, None, false);
                paint_toolbar(canvas, "a", "1", "b");
            });
            let at = |x: i32, y: i32| pixels[(y * 1276 + x) as usize];
            let frame = layout.tabs[active].expect("open").frame;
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
        let layout = Layout::new(860, &NONE_CLOSED);
        let menu = Menu::new(860, &layout);
        let scene = |canvas: &mut Canvas<'_>| {
            paint(canvas, &layout, &TABS, 1, Some(Hit::Close(2)), true);
            paint_menu_rows(canvas, &menu, &TABS, &NONE_CLOSED, 2);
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
            .map(|hover| strip(1276, &NONE_CLOSED, 1, *hover))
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
}
