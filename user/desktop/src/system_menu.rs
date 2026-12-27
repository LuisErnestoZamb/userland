//! The menu of the square at the top right.

use user_gpui::tab_strip::TabIcon;

/// One row of the menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SystemItem {
    PowerOff,
    Suspend,
    Settings,
}

impl SystemItem {
    /// The rows, top to bottom.
    pub const ALL: [SystemItem; 3] = [
        SystemItem::PowerOff,
        SystemItem::Suspend,
        SystemItem::Settings,
    ];

    pub fn title(self) -> &'static str {
        match self {
            SystemItem::PowerOff => "Apagar",
            SystemItem::Suspend => "Suspender",
            SystemItem::Settings => "Configuración",
        }
    }

    pub fn icon(self) -> TabIcon {
        match self {
            SystemItem::PowerOff => TabIcon::Power,
            SystemItem::Suspend => TabIcon::Pause,
            SystemItem::Settings => TabIcon::Sliders,
        }
    }

    /// The kernel has no system call to turn the computer off or suspend it.
    pub fn is_available(self) -> bool {
        self == SystemItem::Settings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rows_are_these_in_this_order() {
        let titles = SystemItem::ALL.map(SystemItem::title);
        assert_eq!(titles, ["Apagar", "Suspender", "Configuración"]);
        let available = SystemItem::ALL.map(SystemItem::is_available);
        assert_eq!(available, [false, false, true]);
    }
}
