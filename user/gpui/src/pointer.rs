//! Pointer event system for the GPUI client.
//!
//! This module provides pointer state management that integrates with the desktop's
//! routed pointer events. It tracks cursor position, hovered elements, and pressed
//! states for interactive widgets.
//!
//! # Integration with Desktop
//!
//! The desktop's `GpuiPointerState` routes events via `PointerUpdate`:
//! - `cursor_pos`: absolute screen coordinates from the desktop's pointer tracking
//! - `buttonPressed`: left button state changes (true = press start, false = release)
//! - `hovered_element`: the element ID under the cursor (None = outside client)
//!
//! Widget hit-testing is performed in the client's coordinate space: (0,0) is the
//! top-left of the client area (after chrome and title bar).

use crate::geometry::{Pixels, Point, Rect};
use core::cell::Cell;

/// Maximum number of tracked elements for hover state.
const MAX_TRACKED_ELEMENTS: usize = 64;

/// A unique identifier for an element for hit-testing.
/// Used to resolve which widget the pointer is over.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, Default)]
pub struct ElementId {
    index: u32,
}

impl ElementId {
    /// Create a new element ID from an index.
    pub const fn from_index(index: u32) -> Self {
        Self { index }
    }

    /// Get the element's index.
    pub const fn index(self) -> u32 {
        self.index
    }
}

/// Pointer state for hover/press tracking within the GPUI client.
///
/// This is the global pointer state that widgets query to determine
/// their visual state (Normal, Hover, Pressed).
pub struct PointerState {
    /// Current cursor position in client coordinates (not screen coords).
    cursor_pos: Cell<Point<Pixels>>,

    /// Element currently under the cursor (for hover state).
    hovered_element: Cell<Option<ElementId>>,

    /// Element currently being pressed.
    pressed_element: Cell<Option<ElementId>>,

    /// Tracked element bounds for hit-testing.
    /// Bounds are stored in client coordinates.
    element_bounds: [Cell<Option<Rect<Pixels>>>; MAX_TRACKED_ELEMENTS],

    /// Whether the left button is currently down.
    button_down: Cell<bool>,
}

impl Default for PointerState {
    fn default() -> Self {
        Self::new()
    }
}

impl PointerState {
    /// Create a new pointer state.
    pub const fn new() -> Self {
        Self {
            cursor_pos: Cell::new(Point {
                x: Pixels(0),
                y: Pixels(0),
            }),
            hovered_element: Cell::new(None),
            pressed_element: Cell::new(None),
            element_bounds: [const { Cell::new(None) }; MAX_TRACKED_ELEMENTS],
            button_down: Cell::new(false),
        }
    }

    /// Update the pointer state from a desktop-routed event.
    ///
    /// This is called by the desktop after it has performed global hit-testing.
    /// The desktop provides:
    /// - `cursor_pos`: absolute screen coordinates (will be converted to client coords)
    /// - `client_origin`: the top-left corner of the client area in screen coords
    /// - `button_pressed`: true on press start, false on release
    /// - `element`: the element the pointer is over (from desktop's global tracking)
    pub fn update(&self, update: PointerUpdate) {
        // Convert screen coordinates to client coordinates
        let client_x = Pixels(
            update
                .cursor_pos
                .x
                .0
                .saturating_sub(update.client_origin.x.0),
        );
        let client_y = Pixels(
            update
                .cursor_pos
                .y
                .0
                .saturating_sub(update.client_origin.y.0),
        );
        self.cursor_pos.set(Point {
            x: client_x,
            y: client_y,
        });

        // Update hover state
        self.hovered_element.set(update.element);

        // Handle button state changes
        if let Some(element) = update.element {
            if update.button_pressed {
                self.pressed_element.set(Some(element));
            } else {
                // Release: only clear pressed if releasing over the same element
                if self.pressed_element.get() == Some(element) {
                    self.pressed_element.set(None);
                }
            }
        } else {
            // Cursor outside client: clear pressed state
            if update.button_pressed {
                self.pressed_element.set(None);
            }
        }

        self.button_down.set(update.button_pressed);
    }

    /// Register element bounds for hit-testing.
    ///
    /// The bounds are in client coordinates. This allows the desktop to
    /// perform global hit-testing and route the correct element ID.
    ///
    /// Returns the element index for later reference.
    pub fn register_element_bounds(&self, element: ElementId, bounds: Rect<Pixels>) {
        let index = element.index() as usize;
        if index < MAX_TRACKED_ELEMENTS {
            self.element_bounds[index].set(Some(bounds));
        }
    }

    /// Get the element under the cursor based on client coordinates.
    ///
    /// Performs hit-testing against registered element bounds.
    /// Returns the first element whose bounds contain the cursor.
    pub fn hit_test(&self) -> Option<ElementId> {
        let pos = self.cursor_pos.get();

        // Check registered elements from last to first (topmost wins)
        for i in (0..MAX_TRACKED_ELEMENTS).rev() {
            if let Some(bounds) = self.element_bounds[i].get() {
                if bounds.contains(pos.x, pos.y) {
                    return Some(ElementId::from_index(i as u32));
                }
            }
        }
        None
    }

    /// Get the current hovered element.
    pub fn hovered_element(&self) -> Option<ElementId> {
        self.hovered_element.get()
    }

    /// Get the currently pressed element.
    pub fn pressed_element(&self) -> Option<ElementId> {
        self.pressed_element.get()
    }

    /// Get the current cursor position in client coordinates.
    pub fn cursor_pos(&self) -> Point<Pixels> {
        self.cursor_pos.get()
    }

    /// Check if the left button is currently down.
    pub fn is_button_down(&self) -> bool {
        self.button_down.get()
    }

    /// Check if a click should activate (press + release over same element).
    /// This is used for click semantics in widgets.
    pub fn should_activate(&self, element: ElementId) -> bool {
        // For now, a release outside clears the pressed state
        // A proper click requires press and release over the same element
        // which is handled by the desktop's click detection
        self.pressed_element.get() == Some(element) && !self.button_down.get()
    }

    /// Clear the pressed state (used when releasing outside an element).
    pub fn clear_pressed(&self) {
        self.pressed_element.set(None);
    }
}

/// An update from the desktop to the pointer state.
///
/// Constructed by the desktop after global hit-testing and coordinate conversion.
#[derive(Clone, Copy, Debug)]
pub struct PointerUpdate {
    /// Cursor position in screen coordinates.
    pub cursor_pos: Point<Pixels>,
    /// Top-left corner of the client area in screen coordinates.
    pub client_origin: Point<Pixels>,
    /// True on press start, false on release.
    pub button_pressed: bool,
    /// The element the pointer is over (after desktop's global hit-test).
    pub element: Option<ElementId>,
}

/// An event for widget state transitions.
///
/// Returned by `pointer_event` when the state changes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PointerEvent {
    /// Cursor entered the element's bounds.
    HoverEnter { element: ElementId },
    /// Cursor exited the element's bounds.
    HoverExit { element: ElementId },
    /// Button press started over the element.
    Press { element: ElementId },
    /// Button was released over the element (click completed).
    Release { element: ElementId, activated: bool },
}

/// Check if a point is inside a rectangle (widget bounds).
///
/// Convenience function for widgets that need local hit-testing.
pub fn contains(bounds: &Rect<Pixels>, x: Pixels, y: Pixels) -> bool {
    bounds.contains(x, y)
}
